use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ash::vk;
use color_eyre::eyre::{OptionExt, Result, WrapErr, bail};
use wgpu::hal::api::Vulkan;

/// How often the engine shows that it is alive while it waits for the GPU.
const BEAT: Duration = Duration::from_millis(50);
/// After this the GPU will not answer anymore; Windows resets it much earlier.
const GIVE_UP: Duration = Duration::from_secs(10);

/// Which graphics card to use when there are several.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdapterChoice {
    /// The fastest one.
    Fast,
    /// The one that saves power, which the window of the editor uses too.
    Economical,
}

/// The open graphics device of the engine.
#[derive(Debug)]
pub(crate) struct Gpu {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pub(crate) info: wgpu::AdapterInfo,
    is_lost: Arc<AtomicBool>,
}

impl Gpu {
    pub(crate) fn open(choice: AdapterChoice) -> Result<Self> {
        let (adapter, device, queue) = match open_compute_queue(choice) {
            Ok(opened) => opened,
            Err(error) => {
                tracing::warn!(?error, "no queue only for computing; long work will delay all windows");
                open_any_queue(choice)?
            }
        };
        let is_lost = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&is_lost);
        device.set_device_lost_callback(move |reason, message| {
            tracing::error!(?reason, message, "the graphics device is lost");
            flag.store(true, Ordering::Relaxed);
        });
        let info = adapter.get_info();
        tracing::info!(adapter = info.name, backend = ?info.backend, kind = ?info.device_type, "graphics device opened");
        Ok(Self {
            device,
            queue,
            info,
            is_lost,
        })
    }

    /// Bytes that are free on the graphics card, when the driver tells.
    pub(crate) fn free_memory(&self) -> Option<u64> {
        // SAFETY: the device is only asked for its properties.
        let device = unsafe { self.device.as_hal::<Vulkan>() }?;
        let physical = device.raw_physical_device();
        let instance = device.shared_instance().raw_instance();
        // SAFETY: the physical device comes from this instance.
        let extensions = unsafe { instance.enumerate_device_extension_properties(physical) }.ok()?;
        let has_budget = extensions
            .iter()
            .any(|extension| extension.extension_name_as_c_str() == Ok(ash::ext::memory_budget::NAME));
        if !has_budget {
            return None;
        }
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
        // SAFETY: the card supports the extension of the structure that is filled in.
        unsafe { instance.get_physical_device_memory_properties2(physical, &mut properties) };
        let heaps = properties.memory_properties;
        (0..heaps.memory_heap_count as usize)
            .filter(|heap| {
                heaps.memory_heaps[*heap]
                    .flags
                    .contains(vk::MemoryHeapFlags::DEVICE_LOCAL)
            })
            .map(|heap| budget.heap_budget[heap].saturating_sub(budget.heap_usage[heap]))
            .max()
    }

    /// Submits work and waits until it is done, calling `beat` all the time; returns how long it took. Because of the
    /// waiting there is never more than one piece of work in flight.
    pub(crate) fn run(&self, encoder: wgpu::CommandEncoder, beat: &mut dyn FnMut()) -> Result<Duration> {
        // ponytail: time on the wall, which includes about 0.1 ms of overhead; timestamp queries would be exact.
        let started = Instant::now();
        let submission = self.queue.submit([encoder.finish()]);
        loop {
            beat();
            let result = self.device.poll(wgpu::PollType::Wait {
                submission_index: submission.clone(),
                timeout: Some(BEAT),
            });
            if self.is_lost.load(Ordering::Relaxed) {
                bail!("the graphics device was lost");
            }
            match result {
                Ok(_) => return Ok(started.elapsed()),
                Err(wgpu::PollError::Timeout) if started.elapsed() < GIVE_UP => {}
                Err(error) => return Err(error).wrap_err("the GPU does not finish its work"),
            }
        }
    }
}

/// Opens a queue that can compute, but not draw.
///
/// Windows puts all windows on the screen with the queue for drawing, and a GPU does not interrupt work there. A long
/// job in that queue stops every window, whichever process and card it belongs to; next to a job in this queue the
/// windows go on. In wgpu only Vulkan allows to choose the queue.
fn open_compute_queue(choice: AdapterChoice) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let adapter = request_adapter(wgpu::Backends::VULKAN, choice)?;
    let descriptor = device_descriptor();
    let opened = {
        // SAFETY: the adapter is only used to open a device; it is not destroyed.
        let vulkan = unsafe { adapter.as_hal::<Vulkan>() }.ok_or_eyre("the adapter does not use Vulkan")?;
        let instance = vulkan.shared_instance().raw_instance();
        // SAFETY: the physical device comes from this instance.
        let families = unsafe { instance.get_physical_device_queue_family_properties(vulkan.raw_physical_device()) };
        let family = families
            .iter()
            .position(|family| {
                family.queue_flags.contains(vk::QueueFlags::COMPUTE)
                    && !family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
            })
            .ok_or_eyre("the graphics card has no queue only for computing")?;
        let family = u32::try_from(family).wrap_err("too many kinds of queues")?;
        // When both want the GPU, drawing the windows goes first.
        let mut priority =
            vk::DeviceQueueGlobalPriorityCreateInfoKHR::default().global_priority(vk::QueueGlobalPriorityKHR::LOW);
        let has_priorities = vulkan
            .physical_device_capabilities()
            .supports_extension(ash::ext::global_priority::NAME);
        // SAFETY: the callback only replaces the queue, with one that exists and can do all the engine needs:
        // computing and copying. The extension it adds is supported, and no feature changes.
        unsafe {
            vulkan.open_with_callback(
                descriptor.required_features,
                &descriptor.required_limits,
                &descriptor.memory_hints,
                Some(Box::new(|arguments| {
                    let mut queue = vk::DeviceQueueCreateInfo::default()
                        .queue_family_index(family)
                        .queue_priorities(&[0.0]);
                    if has_priorities {
                        arguments.extensions.push(ash::ext::global_priority::NAME);
                        queue = queue.push_next(&mut priority);
                    }
                    *arguments.queue_create_infos = vec![queue];
                })),
            )
        }
        .wrap_err("the graphics device could not be opened")?
    };
    // SAFETY: the device was just opened from this adapter with this descriptor.
    let (device, queue) = unsafe { adapter.create_device_from_hal(opened, &descriptor) }
        .wrap_err("the graphics device could not be used")?;
    Ok((adapter, device, queue))
}

fn open_any_queue(choice: AdapterChoice) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let adapter = request_adapter(wgpu::Backends::PRIMARY, choice)?;
    let (device, queue) = pollster::block_on(adapter.request_device(&device_descriptor()))
        .wrap_err("the graphics device could not be opened")?;
    Ok((adapter, device, queue))
}

fn request_adapter(backends: wgpu::Backends, choice: AdapterChoice) -> Result<wgpu::Adapter> {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = backends;
    let instance = wgpu::Instance::new(descriptor);
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: match choice {
            AdapterChoice::Fast => wgpu::PowerPreference::HighPerformance,
            AdapterChoice::Economical => wgpu::PowerPreference::LowPower,
        },
        ..wgpu::RequestAdapterOptions::default()
    }))
    .wrap_err("there is no usable graphics adapter")
}

fn device_descriptor() -> wgpu::DeviceDescriptor<'static> {
    wgpu::DeviceDescriptor {
        label: Some("engine device"),
        #[cfg(test)]
        required_features: wgpu::Features::TIMESTAMP_QUERY
            | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
            | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES,
        ..wgpu::DeviceDescriptor::default()
    }
}

/// Decides how much work to give the GPU at once, so that other programs get their turn in between.
#[derive(Debug)]
pub(crate) struct Budget {
    groups: u32,
}

/// Time one piece of work should take, in milliseconds.
pub(crate) const TARGET_MS: f32 = 3.0;

impl Budget {
    /// Starts small, because nothing is known about the GPU yet.
    pub(crate) fn new() -> Self {
        Self { groups: 4 }
    }

    /// The next piece of `left` groups.
    pub(crate) fn next(&self, left: u32) -> u32 {
        self.groups.min(left)
    }

    /// Learns from a piece of work.
    pub(crate) fn record(&mut self, groups: u32, time: Duration) {
        let fitting = groups as f32 * TARGET_MS / (time.as_secs_f32() * 1000.0).max(0.05);
        // Grows slowly, but shrinks at once. A small rest at the end of a picture says little about larger pieces.
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "limited to twice a small positive number"
        )]
        let fitting = fitting.floor().min(self.groups as f32 * 2.0) as u32;
        if groups == self.groups || fitting < self.groups {
            self.groups = fitting.max(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_settles_at_the_target_time() {
        let mut budget = Budget::new();
        let cost = Duration::from_micros(150);
        for _ in 0..10 {
            let groups = budget.next(u32::MAX);
            budget.record(groups, cost * groups);
        }
        assert!((18..=20).contains(&budget.groups), "{budget:?}");
    }

    #[test]
    fn a_slow_piece_shrinks_the_next_one_at_once() {
        let mut budget = Budget { groups: 100 };
        budget.record(100, Duration::from_millis(300));
        assert_eq!(budget.next(50), 1);
        budget.record(1, Duration::from_secs(5));
        assert_eq!(budget.next(50), 1, "something is always done");
    }

    #[test]
    fn a_quick_rest_does_not_grow_the_work() {
        let mut budget = Budget { groups: 40 };
        budget.record(2, Duration::from_micros(60));
        assert_eq!(budget.next(1000), 40);
    }
}
