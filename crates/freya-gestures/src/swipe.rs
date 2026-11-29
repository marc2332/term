use std::time::{Duration, Instant};

use freya::prelude::{CursorPoint, PointerEventData, TouchEventData};

/// The dominant axis when movement first crosses the lock distance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwipeAxis {
    Horizontal,
    Vertical,
}

/// Displacement in logical pixels from the pointer-down location.
#[derive(Debug, Clone, Copy)]
pub struct SwipeMovement {
    pub dx: f64,
    pub dy: f64,
    pub axis: Option<SwipeAxis>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pointer {
    Mouse,
    Touch(u64),
}

impl From<&PointerEventData> for Pointer {
    fn from(event: &PointerEventData) -> Self {
        match event {
            PointerEventData::Mouse(_) => Self::Mouse,
            PointerEventData::Touch(touch) => Self::Touch(touch.finger_id),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Swipe {
    pointer: Pointer,
    origin: CursorPoint,
    started: Instant,
    axis: Option<SwipeAxis>,
}

impl Swipe {
    fn movement(&self, event: &PointerEventData) -> SwipeMovement {
        let delta = event.global_location() - self.origin;
        SwipeMovement {
            dx: delta.x,
            dy: delta.y,
            axis: self.axis,
        }
    }
}

/// Tracks one mouse or touch gesture, without interpreting it or consuming events.
#[derive(Debug, Clone, PartialEq)]
pub struct SwipeTracker {
    axis_lock_distance: f64,
    active: Option<Swipe>,
}

impl SwipeTracker {
    /// Locks to the dominant axis after a move of at least this many logical pixels.
    pub fn new(axis_lock_distance: f64) -> Self {
        Self {
            axis_lock_distance: axis_lock_distance.max(0.),
            active: None,
        }
    }

    /// Starts tracking a primary pointer down. Another pointer cannot take over.
    pub fn begin(&mut self, event: &PointerEventData) -> bool {
        let pointer = Pointer::from(event);
        if !event.is_primary()
            || self
                .active
                .as_ref()
                .is_some_and(|swipe| swipe.pointer != pointer)
        {
            return false;
        }

        self.active = Some(Swipe {
            pointer,
            origin: event.global_location(),
            started: Instant::now(),
            axis: None,
        });
        true
    }

    /// Whether the tracker is waiting for movement, release, or cancellation.
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Updates the matching gesture. Once locked, the axis stays fixed until release.
    pub fn update(&mut self, event: &PointerEventData) -> Option<SwipeMovement> {
        let swipe = self
            .active
            .as_mut()
            .filter(|swipe| swipe.pointer == Pointer::from(event))?;
        let mut movement = swipe.movement(event);
        let (x, y) = (movement.dx.abs(), movement.dy.abs());
        if movement.axis.is_none() && x.max(y) >= self.axis_lock_distance {
            let axis = if y > x {
                SwipeAxis::Vertical
            } else {
                SwipeAxis::Horizontal
            };
            swipe.axis = Some(axis);
            movement.axis = Some(axis);
        }
        Some(movement)
    }

    /// Ends the matching gesture and returns its final displacement and duration.
    /// A release does not lock an axis if no move did so.
    pub fn release(&mut self, event: &PointerEventData) -> Option<(SwipeMovement, Duration)> {
        let swipe = self
            .active
            .as_ref()
            .filter(|swipe| swipe.pointer == Pointer::from(event))?;
        let released = (swipe.movement(event), swipe.started.elapsed());
        self.active = None;
        Some(released)
    }

    /// Discards the active gesture only if this is its touch cancellation.
    pub fn cancel(&mut self, event: &TouchEventData) -> bool {
        if !self
            .active
            .as_ref()
            .is_some_and(|swipe| swipe.pointer == Pointer::Touch(event.finger_id))
        {
            return false;
        }
        self.active = None;
        true
    }
}
