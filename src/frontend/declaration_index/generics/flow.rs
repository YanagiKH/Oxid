//! Affine state joins at loop heads and at each distinct transfer edge.
use super::*;

/// A snapshot only needs a head index. Nodes are immutable, charged to the
/// generic body, and shared by branches until a field moves or is restored.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Moved {
    Available,
    Whole,
    Partial(usize),
}
#[derive(Clone, Copy)]
pub(super) struct Missing {
    path: Span,
    previous: Moved,
}

pub(super) struct LoopFrame {
    breaks: Vec<Moved>,
    continues: Vec<Moved>,
    repeated: bool,
}

impl Walker<'_, '_> {
    fn missing(&self, index: usize) -> Result<Missing, Box<Diagnostic>> {
        let WalkMode::Definition { moved } = &self.mode else {
            return Err(bad(self.function.name));
        };
        moved
            .get(index)
            .copied()
            .ok_or_else(|| bad(self.function.name))
    }
    pub(super) fn add_move(
        &mut self,
        previous: Moved,
        path: Span,
    ) -> Result<Moved, Box<Diagnostic>> {
        let WalkMode::Definition { moved } = &mut self.mode else {
            return Err(bad(path));
        };
        let index = moved.len();
        self.storage.push(
            moved,
            Missing { path, previous },
            self.allocator,
            self.work,
            path,
        )?;
        Ok(Moved::Partial(index))
    }

    pub(super) fn unavailable(
        &self,
        mut moved: Moved,
        path: Span,
        replacing: bool,
    ) -> Result<bool, Box<Diagnostic>> {
        while let Moved::Partial(index) = moved {
            let missing = self.missing(index)?;
            if let Some(depth) = self.path_order(missing.path, path)? {
                if !replacing || depth == Ordering::Less {
                    return Ok(true);
                }
            }
            moved = missing.previous;
        }
        Ok(moved == Moved::Whole)
    }

    pub(super) fn restore_fields(
        &mut self,
        mut moved: Moved,
        path: Span,
    ) -> Result<Moved, Box<Diagnostic>> {
        // A non-overlapping write can retain the original snapshot.
        if !self.unavailable(moved, path, false)? {
            return Ok(moved);
        }
        let mut restored = Moved::Available;
        while let Moved::Partial(index) = moved {
            let missing = self.missing(index)?;
            if !self.paths_overlap(missing.path, path)? {
                restored = self.add_move(restored, missing.path)?;
            }
            moved = missing.previous;
        }
        Ok(restored)
    }

    pub(super) fn join_moves(
        &mut self,
        mut left: Moved,
        mut right: Moved,
    ) -> Result<Moved, Box<Diagnostic>> {
        if left == right || right == Moved::Available || left == Moved::Whole {
            return Ok(left);
        }
        if right == Moved::Whole || left == Moved::Available {
            return Ok(right);
        }
        // Keep the left index stable when the right-hand set contributes
        // no new unavailable path. Loop saturation relies on this property.
        while let Moved::Partial(index) = right {
            let missing = self.missing(index)?;
            let mut prior = left;
            let mut covered = false;
            while let Moved::Partial(old) = prior {
                let candidate = self.missing(old)?;
                if matches!(
                    self.path_order(candidate.path, missing.path)?,
                    Some(Ordering::Less | Ordering::Equal)
                ) {
                    covered = true;
                    break;
                }
                prior = candidate.previous;
            }
            if !covered {
                left = self.add_move(left, missing.path)?;
            }
            right = missing.previous;
        }
        Ok(left)
    }

    pub(super) fn in_repeated_loop(&self) -> bool {
        self.loop_frames.iter().any(|frame| frame.repeated)
    }

    pub(super) fn record_loop_exit(
        &mut self,
        breaks: bool,
        at: Span,
    ) -> Result<(), Box<Diagnostic>> {
        if !self.abstract_body() || !self.reachable {
            return Ok(());
        }
        let index = self
            .loop_frames
            .len()
            .checked_sub(1)
            .ok_or_else(|| bad(at))?;
        let count = self.loop_frames[index].breaks.len();
        self.work.debit(count as u64, at, "generic loop transfer")?;
        for position in 0..count {
            let previous = if breaks {
                self.loop_frames[index].breaks[position]
            } else {
                self.loop_frames[index].continues[position]
            };
            let moved = self.join_moves(previous, self.bindings[position].moved)?;
            if breaks {
                self.loop_frames[index].breaks[position] = moved;
            } else {
                self.loop_frames[index].continues[position] = moved;
            }
        }
        Ok(())
    }

    pub(super) fn check_loop(
        &mut self,
        condition: Option<ExprId>,
        body: ast::BodyBlockId,
        loops: usize,
        at: Span,
    ) -> Result<Flow, Box<Diagnostic>> {
        let mut head = self.snapshot()?;
        let reachable = self.reachable;
        let mut repeated = false;
        loop {
            self.bindings = head;
            let mut next_head = self.snapshot()?;
            let mut frame = LoopFrame {
                breaks: Vec::new(),
                continues: Vec::new(),
                repeated,
            };
            for _ in &next_head {
                self.storage.push(
                    &mut frame.breaks,
                    Moved::Available,
                    self.allocator,
                    self.work,
                    at,
                )?;
                self.storage.push(
                    &mut frame.continues,
                    Moved::Available,
                    self.allocator,
                    self.work,
                    at,
                )?;
            }
            self.storage
                .push(&mut self.loop_frames, frame, self.allocator, self.work, at)?;
            self.reachable = reachable;
            if let Some(condition) = condition {
                let condition = self.expression(condition)?;
                self.expect(condition, Type::scalar(Ty::Bool), at)?;
            }
            let mut exit = self.snapshot()?;
            let flow = self.block(body, loops + 1)?;
            let frame = self.loop_frames.pop().ok_or_else(|| bad(at))?;
            let mut changed = false;
            for (position, target) in next_head.iter_mut().enumerate() {
                let mut moved = frame.continues[position];
                if flow.falls {
                    moved = self.join_moves(moved, self.bindings[position].moved)?;
                }
                let next = self.join_moves(target.moved, moved)?;
                changed |= next != target.moved;
                target.moved = next;
                exit[position].moved =
                    self.join_moves(exit[position].moved, frame.breaks[position])?;
            }
            if self.abstract_body() && reachable && changed {
                // Availability only decreases at a join. Recheck the next
                // iteration, allowing assignments to restore values before use.
                head = next_head;
                repeated = true;
                continue;
            }
            self.bindings = exit;
            self.reachable = reachable;
            return Ok(Flow {
                returns: flow.returns,
                ..Flow::FALL
            });
        }
    }
}
