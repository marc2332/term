use std::path::PathBuf;
use std::rc::Rc;

use freya::prelude::{AccessibilityId, AccessibilityIdExt, TaskHandle};
use freya::terminal::{TerminalError, TerminalHandle, TerminalId};
use marcterm_protocol::WorkspacePanel;

use crate::workspace::state::NavDirection;
use crate::workspace::{WorkspaceBackend, terminal};

#[derive(PartialEq)]
pub struct PanelTask(TaskHandle, Option<(Rc<WorkspaceBackend>, TerminalId)>);

impl PanelTask {
    pub fn new(handle: TaskHandle, backend: Option<Rc<WorkspaceBackend>>, id: TerminalId) -> Self {
        Self(handle, backend.map(|backend| (backend, id)))
    }
}

impl Drop for PanelTask {
    fn drop(&mut self) {
        self.0.try_cancel();
        if let Some((backend, id)) = &self.1 {
            backend.detach(*id);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, PartialEq)]
pub enum PanelNode {
    Leaf(AccessibilityId, TerminalHandle, Option<Rc<PanelTask>>),
    Horizontal(Box<PanelNode>, Box<PanelNode>),
    Vertical(Box<PanelNode>, Box<PanelNode>),
}

impl PanelNode {
    pub fn new_leaf(
        cwd: Option<PathBuf>,
        backend: Rc<WorkspaceBackend>,
    ) -> Result<(AccessibilityId, Self), TerminalError> {
        let id = AccessibilityId::new_unique();
        let handle = terminal(backend, cwd, None)?;
        Ok((id, PanelNode::Leaf(id, handle, None)))
    }

    pub(super) fn workspace_layout(&self, backend: &WorkspaceBackend) -> Option<WorkspacePanel> {
        Some(match self {
            Self::Leaf(_, handle, _) => WorkspacePanel::Leaf {
                cwd: handle.cwd().or_else(|| backend.cwd(handle.id())),
                session_id: backend.session_id(handle.id())?,
            },
            Self::Horizontal(first, second) => WorkspacePanel::Horizontal(
                Box::new(first.workspace_layout(backend)?),
                Box::new(second.workspace_layout(backend)?),
            ),
            Self::Vertical(first, second) => WorkspacePanel::Vertical(
                Box::new(first.workspace_layout(backend)?),
                Box::new(second.workspace_layout(backend)?),
            ),
        })
    }

    /// Find the neighbour of `target` in the given direction.
    pub fn find_neighbour(
        &self,
        target: AccessibilityId,
        dir: NavDirection,
    ) -> Option<AccessibilityId> {
        match self {
            PanelNode::Leaf(..) => None,
            PanelNode::Horizontal(a, b) => {
                let in_a = a.contains(target);
                let in_b = b.contains(target);
                match dir {
                    NavDirection::Right if in_a => a.find_neighbour(target, dir).or_else(|| {
                        a.leaf_fraction(target, Axis::Vertical)
                            .and_then(|frac| b.leaf_at_fraction(frac, Axis::Vertical))
                    }),
                    NavDirection::Left if in_b => b.find_neighbour(target, dir).or_else(|| {
                        b.leaf_fraction(target, Axis::Vertical)
                            .and_then(|frac| a.leaf_at_fraction(frac, Axis::Vertical))
                    }),
                    _ if in_a => a.find_neighbour(target, dir),
                    _ if in_b => b.find_neighbour(target, dir),
                    _ => None,
                }
            }
            PanelNode::Vertical(a, b) => {
                let in_a = a.contains(target);
                let in_b = b.contains(target);
                match dir {
                    NavDirection::Down if in_a => a.find_neighbour(target, dir).or_else(|| {
                        a.leaf_fraction(target, Axis::Horizontal)
                            .and_then(|frac| b.leaf_at_fraction(frac, Axis::Horizontal))
                    }),
                    NavDirection::Up if in_b => b.find_neighbour(target, dir).or_else(|| {
                        b.leaf_fraction(target, Axis::Horizontal)
                            .and_then(|frac| a.leaf_at_fraction(frac, Axis::Horizontal))
                    }),
                    _ if in_a => a.find_neighbour(target, dir),
                    _ if in_b => b.find_neighbour(target, dir),
                    _ => None,
                }
            }
        }
    }

    pub fn contains(&self, id: AccessibilityId) -> bool {
        match self {
            PanelNode::Leaf(pid, ..) => *pid == id,
            PanelNode::Horizontal(a, b) | PanelNode::Vertical(a, b) => {
                a.contains(id) || b.contains(id)
            }
        }
    }

    pub fn leaves(&self) -> Vec<AccessibilityId> {
        match self {
            PanelNode::Leaf(id, ..) => vec![*id],
            PanelNode::Horizontal(a, b) | PanelNode::Vertical(a, b) => {
                let mut v = a.leaves();
                v.extend(b.leaves());
                v
            }
        }
    }

    pub fn leaf_fraction(&self, id: AccessibilityId, axis: Axis) -> Option<f64> {
        match self {
            PanelNode::Leaf(pid, ..) if *pid == id => Some(0.0),
            PanelNode::Leaf(..) => None,
            PanelNode::Horizontal(a, b) => {
                if a.contains(id) {
                    a.leaf_fraction(id, axis)
                        .map(|f| if axis == Axis::Horizontal { f * 0.5 } else { f })
                } else if b.contains(id) {
                    b.leaf_fraction(id, axis).map(|f| {
                        if axis == Axis::Horizontal {
                            0.5 + f * 0.5
                        } else {
                            f
                        }
                    })
                } else {
                    None
                }
            }
            PanelNode::Vertical(a, b) => {
                if a.contains(id) {
                    a.leaf_fraction(id, axis).map(
                        |f| {
                            if axis == Axis::Vertical { f * 0.5 } else { f }
                        },
                    )
                } else if b.contains(id) {
                    b.leaf_fraction(id, axis).map(|f| {
                        if axis == Axis::Vertical {
                            0.5 + f * 0.5
                        } else {
                            f
                        }
                    })
                } else {
                    None
                }
            }
        }
    }

    pub fn leaf_at_fraction(&self, fraction: f64, axis: Axis) -> Option<AccessibilityId> {
        match self {
            PanelNode::Leaf(id, ..) => Some(*id),
            PanelNode::Horizontal(a, b) => {
                if axis == Axis::Horizontal {
                    if fraction < 0.5 {
                        a.leaf_at_fraction(fraction * 2.0, axis)
                    } else {
                        b.leaf_at_fraction((fraction - 0.5) * 2.0, axis)
                    }
                } else {
                    a.leaf_at_fraction(fraction, axis)
                }
            }
            PanelNode::Vertical(a, b) => {
                if axis == Axis::Vertical {
                    if fraction < 0.5 {
                        a.leaf_at_fraction(fraction * 2.0, axis)
                    } else {
                        b.leaf_at_fraction((fraction - 0.5) * 2.0, axis)
                    }
                } else {
                    a.leaf_at_fraction(fraction, axis)
                }
            }
        }
    }

    pub fn leaf_handle(&self) -> Option<&TerminalHandle> {
        match self {
            PanelNode::Leaf(_, h, _) => Some(h),
            _ => None,
        }
    }

    pub fn panel_task(&self, id: AccessibilityId) -> Option<Rc<PanelTask>> {
        match self {
            PanelNode::Leaf(pid, _, task) if *pid == id => task.clone(),
            PanelNode::Leaf(..) => None,
            PanelNode::Horizontal(a, b) | PanelNode::Vertical(a, b) => {
                a.panel_task(id).or_else(|| b.panel_task(id))
            }
        }
    }

    pub fn set_task(&mut self, id: AccessibilityId, task: Rc<PanelTask>) {
        match self {
            PanelNode::Leaf(pid, _, t) if *pid == id => *t = Some(task),
            PanelNode::Leaf(..) => {}
            PanelNode::Horizontal(a, b) | PanelNode::Vertical(a, b) => {
                a.set_task(id, task.clone());
                b.set_task(id, task);
            }
        }
    }

    pub fn handle(&self, id: AccessibilityId) -> Option<&TerminalHandle> {
        match self {
            PanelNode::Leaf(pid, h, _) if *pid == id => Some(h),
            PanelNode::Leaf(..) => None,
            PanelNode::Horizontal(a, b) | PanelNode::Vertical(a, b) => {
                a.handle(id).or_else(|| b.handle(id))
            }
        }
    }

    /// Leaf node for `id`, if any.
    pub fn leaf(&self, id: AccessibilityId) -> Option<&PanelNode> {
        match self {
            PanelNode::Leaf(pid, ..) if *pid == id => Some(self),
            PanelNode::Leaf(..) => None,
            PanelNode::Horizontal(a, b) | PanelNode::Vertical(a, b) => {
                a.leaf(id).or_else(|| b.leaf(id))
            }
        }
    }

    fn leaf_mut(&mut self, target: AccessibilityId) -> Option<&mut Self> {
        match self {
            Self::Leaf(id, ..) if *id == target => Some(self),
            Self::Leaf(..) => None,
            Self::Horizontal(first, second) | Self::Vertical(first, second) => {
                first.leaf_mut(target).or_else(|| second.leaf_mut(target))
            }
        }
    }

    pub fn visit_leaves(&self, visitor: &mut impl FnMut(&Self, AccessibilityId, &TerminalHandle)) {
        match self {
            Self::Leaf(id, handle, _) => visitor(self, *id, handle),
            Self::Horizontal(first, second) | Self::Vertical(first, second) => {
                first.visit_leaves(visitor);
                second.visit_leaves(visitor);
            }
        }
    }

    pub fn swap_leaves(&mut self, first: AccessibilityId, second: AccessibilityId) {
        let (Self::Horizontal(left, right) | Self::Vertical(left, right)) = self else {
            return;
        };

        if left.contains(first) && left.contains(second) {
            left.swap_leaves(first, second);
        } else if right.contains(first) && right.contains(second) {
            right.swap_leaves(first, second);
        } else if let (Some(first_leaf), Some(second_leaf)) =
            (left.leaf_mut(first), right.leaf_mut(second))
        {
            std::mem::swap(first_leaf, second_leaf);
        } else if let (Some(first_leaf), Some(second_leaf)) =
            (right.leaf_mut(first), left.leaf_mut(second))
        {
            std::mem::swap(first_leaf, second_leaf);
        }
    }

    pub fn replace_leaf(&mut self, target: AccessibilityId, replacement: Self) {
        if let Some(leaf) = self.leaf_mut(target) {
            *leaf = replacement;
        }
    }

    pub fn remove_leaf(&mut self, target: AccessibilityId) -> bool {
        let (Self::Horizontal(first, second) | Self::Vertical(first, second)) = self else {
            return false;
        };

        if matches!(first.as_ref(), Self::Leaf(id, ..) if *id == target) {
            *self = std::mem::replace(second.as_mut(), first.as_ref().clone());
            true
        } else if matches!(second.as_ref(), Self::Leaf(id, ..) if *id == target) {
            *self = std::mem::replace(first.as_mut(), second.as_ref().clone());
            true
        } else {
            first.remove_leaf(target) || second.remove_leaf(target)
        }
    }
}
