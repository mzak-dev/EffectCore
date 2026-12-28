use serde::de::value::MapAccessDeserializer;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

/// How a parameter gets from one key to the next.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Interpolation {
    /// Keeps the value until the next key.
    Constant,
    /// In a straight line.
    Linear,
    /// Starts and ends slowly.
    #[default]
    Smooth,
    /// Along a curve with handles.
    Bezier,
}

/// The end of a handle of a [`Interpolation::Bezier`] curve, seen from its key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Handle {
    /// Distance in frames; a handle never reaches beyond the neighboring key.
    pub frames: f32,
    /// Difference of the value.
    pub value: f32,
}

/// A value at a frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Key {
    /// Where on the timeline.
    pub frame: u32,
    /// The value there.
    pub value: f32,
    /// The way to the next key.
    #[serde(default)]
    pub interpolation: Interpolation,
    /// Handle on the side of the key before.
    #[serde(default)]
    pub before: Handle,
    /// Handle on the side of the key after.
    #[serde(default)]
    pub after: Handle,
}

impl Key {
    /// A key without handles.
    pub fn new(frame: u32, value: f32, interpolation: Interpolation) -> Self {
        Self {
            frame,
            value,
            interpolation,
            before: Handle::default(),
            after: Handle::default(),
        }
    }
}

/// The value of a parameter: a constant as long as there are no keys.
///
/// Files may also have a plain number for a constant.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Value {
    /// Used while there are no keys.
    pub constant: f32,
    /// In the order of their frames, each frame at most once.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    keys: Vec<Key>,
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Whole {
            constant: Option<f32>,
            #[serde(default)]
            keys: Vec<Key>,
        }

        struct NumberOrWhole;

        #[expect(clippy::cast_possible_truncation, reason = "parameters have the precision of f32")]
        impl<'de> Visitor<'de> for NumberOrWhole {
            type Value = Value;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a number, or an object with `constant` or `keys`")
            }

            fn visit_f64<E>(self, number: f64) -> Result<Value, E> {
                Ok((number as f32).into())
            }

            fn visit_i64<E>(self, number: i64) -> Result<Value, E> {
                Ok((number as f32).into())
            }

            fn visit_u64<E>(self, number: u64) -> Result<Value, E> {
                Ok((number as f32).into())
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Value, A::Error> {
                let Whole { constant, keys } = Whole::deserialize(MapAccessDeserializer::new(map))?;
                let constant = constant
                    .or_else(|| keys.first().map(|key| key.value))
                    .ok_or_else(|| serde::de::Error::custom("a value needs `constant` or `keys`"))?;
                Ok(Value { constant, keys })
            }
        }

        deserializer.deserialize_any(NumberOrWhole)
    }
}

impl From<f32> for Value {
    fn from(constant: f32) -> Self {
        Self {
            constant,
            keys: Vec::new(),
        }
    }
}

impl Value {
    /// A value with keys, which may come in any order.
    pub fn keyed(keys: impl IntoIterator<Item = Key>) -> Self {
        let mut value = Self::default();
        for key in keys {
            value.set_key(key);
        }
        value.constant = value.at(0.0);
        value
    }

    /// The keys in the order of their frames.
    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    /// The key at exactly this frame.
    pub fn key(&self, frame: u32) -> Option<&Key> {
        let index = self.keys.binary_search_by_key(&frame, |key| key.frame).ok()?;
        self.keys.get(index)
    }

    /// Adds a key, in place of one at the same frame.
    pub fn set_key(&mut self, key: Key) {
        match self.keys.binary_search_by_key(&key.frame, |other| other.frame) {
            Ok(index) => self.keys[index] = key,
            Err(index) => self.keys.insert(index, key),
        }
    }

    /// Removes the key at a frame. The last one leaves its value behind as the constant.
    pub fn remove_key(&mut self, frame: u32) -> Option<Key> {
        let index = self.keys.binary_search_by_key(&frame, |key| key.frame).ok()?;
        let key = self.keys.remove(index);
        if self.keys.is_empty() {
            self.constant = key.value;
        }
        Some(key)
    }

    /// Moves the key at a frame, at most up to its neighbors. Returns where it is then.
    pub fn move_key(&mut self, from: u32, to: u32) -> Option<u32> {
        let index = self.keys.binary_search_by_key(&from, |key| key.frame).ok()?;
        let lowest = index
            .checked_sub(1)
            .and_then(|before| self.keys.get(before))
            .map_or(0, |key| key.frame + 1);
        let highest = self.keys.get(index + 1).map_or(u32::MAX, |key| key.frame - 1);
        let key = self.keys.get_mut(index)?;
        key.frame = to.clamp(lowest, highest);
        Some(key.frame)
    }

    /// Changes how the curve goes on after a key. A new Bezier curve gets handles that can be taken hold of.
    pub fn set_interpolation(&mut self, frame: u32, interpolation: Interpolation) {
        let Ok(index) = self.keys.binary_search_by_key(&frame, |key| key.frame) else {
            return;
        };
        self.keys[index].interpolation = interpolation;
        if interpolation != Interpolation::Bezier || index + 1 >= self.keys.len() {
            return;
        }
        let third = (self.keys[index + 1].frame - frame) as f32 / 3.0;
        let after = &mut self.keys[index].after;
        if *after == Handle::default() {
            after.frames = third;
        }
        let before = &mut self.keys[index + 1].before;
        if *before == Handle::default() {
            before.frames = -third;
        }
    }

    /// Changes the value at a frame: the key there, a new key, or the constant while there are no keys.
    pub fn set_at(&mut self, frame: u32, value: f32) {
        if self.keys.is_empty() {
            self.constant = value;
        } else if let Ok(index) = self.keys.binary_search_by_key(&frame, |key| key.frame) {
            self.keys[index].value = value;
        } else {
            let before = self.keys.iter().rev().find(|key| key.frame < frame);
            let interpolation = before.map_or_else(Interpolation::default, |key| key.interpolation);
            self.set_key(Key::new(frame, value, interpolation));
        }
    }

    /// The value at a time in frames.
    pub fn at(&self, frame: f32) -> f32 {
        let after = self.keys.partition_point(|key| key.frame as f32 <= frame);
        let (before, after) = match (
            after.checked_sub(1).and_then(|i| self.keys.get(i)),
            self.keys.get(after),
        ) {
            (Some(before), Some(after)) => (before, after),
            (Some(only), None) | (None, Some(only)) => return only.value,
            (None, None) => return self.constant,
        };
        let span = (after.frame - before.frame) as f32;
        let part = (frame - before.frame as f32) / span;
        let mix = |part: f32| before.value + (after.value - before.value) * part;
        match before.interpolation {
            Interpolation::Constant => before.value,
            Interpolation::Linear => mix(part),
            Interpolation::Smooth => mix(part * part * (3.0 - 2.0 * part)),
            Interpolation::Bezier => bezier(before, after, span, part),
        }
    }

    /// Repairs what a file may contain: keys out of order, twice at a frame, or with impossible numbers.
    pub(crate) fn repair(&mut self) {
        for key in std::mem::take(&mut self.keys) {
            let numbers = [
                key.value,
                key.before.frames,
                key.before.value,
                key.after.frames,
                key.after.value,
            ];
            if numbers.iter().all(|number| number.is_finite()) {
                self.set_key(key);
            }
        }
    }
}

fn bezier(before: &Key, after: &Key, span: f32, part: f32) -> f32 {
    let cubic = |a: f32, b: f32, c: f32, d: f32, t: f32| {
        let rest = 1.0 - t;
        rest * rest * rest * a + 3.0 * rest * rest * t * b + 3.0 * rest * t * t * c + t * t * t * d
    };
    // Handles inside of the span keep the curve from going back in time, so halving finds the only place.
    let start = (before.after.frames / span).clamp(0.0, 1.0);
    let end = 1.0 + (after.before.frames / span).clamp(-1.0, 0.0);
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..24 {
        let middle = f32::midpoint(low, high);
        if cubic(0.0, start, end, 1.0, middle) < part {
            low = middle;
        } else {
            high = middle;
        }
    }
    cubic(
        before.value,
        before.value + before.after.value,
        after.value + after.before.value,
        after.value,
        f32::midpoint(low, high),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn between(interpolation: Interpolation) -> Value {
        Value::keyed([Key::new(20, 3.0, interpolation), Key::new(10, 1.0, interpolation)])
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn every_way_between_keys_starts_and_ends_at_them() {
        for (interpolation, quarter) in [
            (Interpolation::Constant, 1.0),
            (Interpolation::Linear, 1.5),
            (Interpolation::Smooth, 1.3125),
        ] {
            let value = between(interpolation);
            assert!(close(value.at(0.0), 1.0) && close(value.at(10.0), 1.0));
            assert!(close(value.at(20.0), 3.0) && close(value.at(99.0), 3.0));
            assert!(close(value.at(12.5), quarter), "{interpolation:?}: {}", value.at(12.5));
        }
    }

    #[test]
    fn handles_bend_a_curve() {
        let mut value = between(Interpolation::Bezier);
        let straight = value.at(12.5);
        let mut key = value.keys()[0];
        key.after = Handle {
            frames: 5.0,
            value: 4.0,
        };
        value.set_key(key);
        assert!(value.at(12.5) > straight + 0.5);
        key.after.frames = 1.0e9;
        value.set_key(key);
        assert!(value.at(15.0).is_finite(), "a handle that is too long is cut");
    }

    #[test]
    fn a_moved_key_stays_between_its_neighbors() {
        let mut value = Value::keyed([10, 20, 30].map(|frame| Key::new(frame, 1.0, Interpolation::Linear)));
        assert_eq!(value.move_key(20, 25), Some(25));
        assert_eq!(value.move_key(25, 99), Some(29));
        assert_eq!(value.move_key(29, 0), Some(11));
        assert_eq!(value.move_key(30, 500), Some(500));
        assert_eq!(value.move_key(5, 6), None);
        value.set_interpolation(11, Interpolation::Bezier);
        assert!(value.keys()[1].after.frames > 0.0 && value.keys()[2].before.frames < 0.0);
        assert_eq!(value.keys()[1].before, Handle::default());
    }

    #[test]
    fn a_changed_value_becomes_a_key_only_when_there_are_keys() {
        let mut value = Value::from(2.0);
        value.set_at(5, 4.0);
        assert!(value.keys().is_empty() && close(value.at(0.0), 4.0));
        value.set_key(Key::new(3, 1.0, Interpolation::Linear));
        value.set_at(9, 7.0);
        assert_eq!(value.keys().len(), 2);
        assert!(value.remove_key(3).is_some() && value.remove_key(3).is_none());
        value.remove_key(9);
        assert!(close(value.constant, 7.0), "the last key leaves its value");
    }
}
