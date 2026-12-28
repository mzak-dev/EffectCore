use std::any::Any;
use std::cell::RefCell;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::rc::{Rc, Weak};

use crate::app::{App, Context};

/// Identity of an entity; stays unique after the entity is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntityId {
    index: u32,
    generation: u32,
}

/// Released handles report here, and the app frees the values when it is safe.
type Graveyard = Rc<RefCell<Vec<EntityId>>>;

#[derive(Debug)]
struct Token {
    id: EntityId,
    graveyard: Graveyard,
}

impl Drop for Token {
    fn drop(&mut self) {
        self.graveyard.borrow_mut().push(self.id);
    }
}

/// Shared handle to a value of type `T` owned by the [`App`].
pub struct Entity<T> {
    token: Rc<Token>,
    marker: PhantomData<fn() -> T>,
}

/// Handle that does not keep the value alive.
pub struct WeakEntity<T> {
    id: EntityId,
    token: Weak<Token>,
    marker: PhantomData<fn() -> T>,
}

impl<T> fmt::Debug for Entity<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Entity<{}>({:?})", std::any::type_name::<T>(), self.token.id)
    }
}

impl<T> fmt::Debug for WeakEntity<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WeakEntity<{}>({:?})", std::any::type_name::<T>(), self.id)
    }
}

impl<T> Clone for Entity<T> {
    fn clone(&self) -> Self {
        Self {
            token: Rc::clone(&self.token),
            marker: PhantomData,
        }
    }
}

impl<T> Clone for WeakEntity<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            token: Weak::clone(&self.token),
            marker: PhantomData,
        }
    }
}

impl<T> PartialEq for Entity<T> {
    fn eq(&self, other: &Self) -> bool {
        self.token.id == other.token.id
    }
}

impl<T> Eq for Entity<T> {}

impl<T> Hash for Entity<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.token.id.hash(state);
    }
}

impl<T: 'static> Entity<T> {
    /// Identity of the value.
    pub fn id(&self) -> EntityId {
        self.token.id
    }

    /// A handle that does not keep the value alive.
    pub fn downgrade(&self) -> WeakEntity<T> {
        WeakEntity {
            id: self.token.id,
            token: Rc::downgrade(&self.token),
            marker: PhantomData,
        }
    }

    /// Borrows the value.
    ///
    /// # Panics
    ///
    /// Panics when called while the same value is being updated.
    pub fn read<'app>(&self, cx: &'app App) -> &'app T {
        cx.entities.read(self.token.id)
    }

    /// Runs `update` with exclusive access to the value.
    ///
    /// # Panics
    ///
    /// Panics when called while the same value is already being updated.
    pub fn update<R>(&self, cx: &mut App, update: impl FnOnce(&mut T, &mut Context<'_, T>) -> R) -> R {
        let mut value = cx.entities.take(self.token.id);
        let result = value.downcast_mut::<T>().map(|value| {
            let mut context = Context::new(cx, self.clone());
            update(value, &mut context)
        });
        cx.entities.put_back(self.token.id, value);
        #[expect(
            clippy::expect_used,
            reason = "the handle's type parameter was fixed when the value was stored"
        )]
        result.expect("entity has the type of its handle")
    }
}

impl<T: 'static> WeakEntity<T> {
    /// Identity of the value.
    pub fn id(&self) -> EntityId {
        self.id
    }

    /// A strong handle, if the value still exists.
    pub fn upgrade(&self) -> Option<Entity<T>> {
        Some(Entity {
            token: self.token.upgrade()?,
            marker: PhantomData,
        })
    }

    /// Runs `update` if the value still exists.
    pub fn update<R>(&self, cx: &mut App, update: impl FnOnce(&mut T, &mut Context<'_, T>) -> R) -> Option<R> {
        Some(self.upgrade()?.update(cx, update))
    }
}

struct Slot {
    generation: u32,
    /// `None` while the value is being updated or the slot is free.
    value: Option<Box<dyn Any>>,
}

/// Owner of all entity values.
#[derive(Default)]
pub(crate) struct EntityMap {
    slots: Vec<Slot>,
    free: Vec<u32>,
    graveyard: Graveyard,
}

impl EntityMap {
    /// Allocates a handle whose value is stored later with [`put_back`](Self::put_back).
    pub(crate) fn reserve<T>(&mut self) -> Entity<T> {
        let index = self.free.pop().unwrap_or_else(|| {
            self.slots.push(Slot {
                generation: 0,
                value: None,
            });
            u32::try_from(self.slots.len() - 1).unwrap_or(u32::MAX)
        });
        let id = EntityId {
            index,
            generation: self.slots[index as usize].generation,
        };
        Entity {
            token: Rc::new(Token {
                id,
                graveyard: Rc::clone(&self.graveyard),
            }),
            marker: PhantomData,
        }
    }

    fn read<T: 'static>(&self, id: EntityId) -> &T {
        let value = self.slots.get(id.index as usize).and_then(|slot| slot.value.as_ref());
        #[expect(
            clippy::expect_used,
            reason = "documented panic; a silent fallback has no value to return"
        )]
        value
            .and_then(|value| value.downcast_ref())
            .expect("entity is not being updated")
    }

    #[expect(
        clippy::expect_used,
        reason = "documented panic; a silent fallback has no value to return"
    )]
    fn take(&mut self, id: EntityId) -> Box<dyn Any> {
        self.slots
            .get_mut(id.index as usize)
            .and_then(|slot| slot.value.take())
            .expect("entity is not being updated already")
    }

    pub(crate) fn put_back(&mut self, id: EntityId, value: Box<dyn Any>) {
        if let Some(slot) = self.slots.get_mut(id.index as usize) {
            slot.value = Some(value);
        }
    }

    /// Frees values nobody refers to anymore; returns their ids.
    pub(crate) fn collect(&mut self) -> Vec<EntityId> {
        let mut freed = Vec::new();
        loop {
            let dead = std::mem::take(&mut *self.graveyard.borrow_mut());
            if dead.is_empty() {
                return freed;
            }
            for id in dead {
                if let Some(slot) = self.slots.get_mut(id.index as usize) {
                    slot.generation += 1;
                    // Dropping the value may release further handles, which the next round picks up.
                    drop(slot.value.take());
                    self.free.push(id.index);
                    freed.push(id);
                }
            }
        }
    }
}
