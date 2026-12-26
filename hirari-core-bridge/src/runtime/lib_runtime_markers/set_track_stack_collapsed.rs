impl HirariCore {


    pub fn set_track_stack_collapsed(&self, id: u32, collapsed: bool) -> bool {
        let Ok(mut stacks) = self.track_stacks.lock() else {
            return false;
        };
        let Some(stack) = stacks.iter_mut().find(|stack| stack.id == id) else {
            return false;
        };
        stack.collapsed = collapsed;
        true
    }

    pub fn delete_track_stack(&self, id: u32) -> bool {
        if id == 0 {
            return false;
        }
        let Some(stack) = (match self.track_stacks.lock() {
            Ok(stacks) => stacks.iter().find(|stack| stack.id == id).cloned(),
            Err(_) => None,
        }) else {
            return false;
        };
        if stack.muted || stack.solo {
            if let Some(engine) = self.engine_opt() {
                if let Some(states) = self.stack_member_states(&stack.member_track_ids) {
                    if stack.muted {
                        let baseline = self
                            .track_stack_muted_members
                            .lock()
                            .ok()
                            .and_then(|maps| maps.get(&id).cloned())
                            .unwrap_or_default();
                        let targets: Vec<(u32, bool)> = stack
                            .member_track_ids
                            .iter()
                            .map(|member| (*member, baseline.contains(member)))
                            .collect();
                        let _ = Self::apply_stack_member_toggle(engine, &states, &targets, true);
                    }
                    if stack.solo {
                        let baseline = self
                            .track_stack_solo_members
                            .lock()
                            .ok()
                            .and_then(|maps| maps.get(&id).cloned())
                            .unwrap_or_default();
                        let targets: Vec<(u32, bool)> = stack
                            .member_track_ids
                            .iter()
                            .map(|member| (*member, baseline.contains(member)))
                            .collect();
                        let _ = Self::apply_stack_member_toggle(engine, &states, &targets, false);
                    }
                }
            }
        }
        if let Ok(mut maps) = self.track_stack_muted_members.lock() {
            maps.remove(&id);
        }
        if let Ok(mut maps) = self.track_stack_solo_members.lock() {
            maps.remove(&id);
        }
        let Ok(mut stacks) = self.track_stacks.lock() else {
            return false;
        };
        let before = stacks.len();
        stacks.retain(|stack| stack.id != id);
        if stacks.len() == before {
            return false;
        }
        drop(stacks);
        self.apply_track_stack_gains()
    }

    pub fn add_track_stack_member(&self, stack_id: u32, track_id: u32) -> bool {
        if stack_id == 0 || track_id == 0 {
            return false;
        }
        let (muted, solo) = {
            let Ok(mut stacks) = self.track_stacks.lock() else {
                return false;
            };
            let Some(stack) = stacks.iter_mut().find(|stack| stack.id == stack_id) else {
                return false;
            };
            if stack.member_track_ids.contains(&track_id) {
                return true;
            }
            stack.member_track_ids.push(track_id);
            stack.member_track_ids.sort_unstable();
            (stack.muted, stack.solo)
        };
        if let (Ok(mut bases), Some(engine)) =
            (self.track_stack_base_volumes.lock(), self.engine_opt())
        {
            bases
                .entry(track_id)
                .or_insert_with(|| engine.get_track_volume(track_id));
        }
        let rollback = |core: &Self| {
            if let Ok(mut stacks) = core.track_stacks.lock() {
                if let Some(stack) = stacks.iter_mut().find(|stack| stack.id == stack_id) {
                    stack.member_track_ids.retain(|member| *member != track_id);
                }
            }
            let _ = core.apply_track_stack_gains();
        };
        if !self.apply_track_stack_gains() {
            rollback(self);
            return false;
        }
        if muted || solo {
            let Some(engine) = self.engine_opt() else {
                rollback(self);
                return false;
            };
            let Some(states) = self.stack_member_states(&[track_id]) else {
                rollback(self);
                return false;
            };
            let Some(&(was_muted, was_solo)) = states.get(&track_id) else {
                rollback(self);
                return false;
            };
            if muted {
                if !engine.set_track_mute(track_id, true) {
                    rollback(self);
                    return false;
                }
                if was_muted {
                    if let Ok(mut maps) = self.track_stack_muted_members.lock() {
                        let entry = maps.entry(stack_id).or_default();
                        if !entry.contains(&track_id) {
                            entry.push(track_id);
                            entry.sort_unstable();
                        }
                    }
                }
            }
            if solo {
                if !engine.set_track_solo(track_id, true) {
                    if muted {
                        let _ = engine.set_track_mute(track_id, was_muted);
                        if was_muted {
                            if let Ok(mut maps) = self.track_stack_muted_members.lock() {
                                if let Some(entry) = maps.get_mut(&stack_id) {
                                    entry.retain(|member| *member != track_id);
                                }
                            }
                        }
                    }
                    rollback(self);
                    return false;
                }
                if was_solo {
                    if let Ok(mut maps) = self.track_stack_solo_members.lock() {
                        let entry = maps.entry(stack_id).or_default();
                        if !entry.contains(&track_id) {
                            entry.push(track_id);
                            entry.sort_unstable();
                        }
                    }
                }
            }
        }
        true
    }

}
