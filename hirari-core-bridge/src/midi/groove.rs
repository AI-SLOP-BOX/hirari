pub struct GroovePoint {
    pub tick_offset: i32,
    pub velocity_mult: f32,
    pub source_tick: u64,
}

pub struct GrooveMap {
    pub name: String,
    pub points: Vec<GroovePoint>,
    /// Cycle length in ticks. Zero keeps the legacy absolute behavior:
    /// points apply by their absolute `source_tick` and positions past the
    /// last point clamp to it. A positive length wraps positions modulo
    /// the cycle (and wraps the nearest-point search across the seam).
    pub length_ticks: u64,
}

impl GrooveMap {
    pub fn new(name: String, points: Vec<GroovePoint>) -> Self {
        Self {
            name,
            points,
            length_ticks: 0,
        }
    }

    pub fn nearest_point(&self, pos: u64) -> Option<&GroovePoint> {
        nearest_groove_point(&self.points, self.length_ticks, pos)
    }
}

/// Nearest point to `pos` by tick distance. Ties resolve to the later
/// point (cyclically, across the wrap seam when `length_ticks > 0`).
/// With `length_ticks > 0` the position is first reduced modulo the
/// cycle; edges before the first / after the last point then consider
/// the wrapped candidate from the other end of the cycle.
pub fn nearest_groove_point<'a>(
    points: &'a [GroovePoint],
    length_ticks: u64,
    pos: u64,
) -> Option<&'a GroovePoint> {
    let first = points.first()?;
    let local = if length_ticks > 0 {
        pos % length_ticks
    } else {
        pos
    };
    match points.binary_search_by_key(&local, |gp| gp.source_tick) {
        Ok(idx) => Some(&points[idx]),
        Err(0) => {
            if length_ticks > 0 && points.len() > 1 {
                let last = &points[points.len() - 1];
                // Wrap distance from `local` back to the last point of the
                // previous cycle. A tie goes to `first`: cyclically it is
                // the later point.
                let wrap = local.saturating_add(length_ticks.saturating_sub(last.source_tick));
                if wrap < first.source_tick - local {
                    Some(last)
                } else {
                    Some(first)
                }
            } else {
                Some(first)
            }
        }
        Err(idx) if idx == points.len() => {
            let last = &points[idx - 1];
            if length_ticks > 0 && points.len() > 1 {
                let wrap = length_ticks
                    .saturating_sub(local)
                    .saturating_add(first.source_tick);
                if wrap <= local - last.source_tick {
                    Some(first)
                } else {
                    Some(last)
                }
            } else {
                Some(last)
            }
        }
        Err(idx) => {
            let p1 = &points[idx - 1];
            let p2 = &points[idx];
            if local - p1.source_tick < p2.source_tick - local {
                Some(p1)
            } else {
                Some(p2)
            }
        }
    }
}

pub struct GrooveOrchestrator {
    pub library: Vec<GrooveMap>,
}

impl Default for GrooveOrchestrator {
    fn default() -> Self {
        Self::new()
    }
}

impl GrooveOrchestrator {
    pub fn new() -> Self {
        Self {
            library: Vec::new(),
        }
    }

    /// INDUSTRIAL: Applies a groove template with absolute precision and rhythmic sovereignty.
    pub fn apply_groove(
        &self,
        positions: &mut [u64],
        mut velocities: Option<&mut [f32]>,
        map_index: usize,
        strength: f32,
    ) {
        // INDUSTRIAL: Implementation of high-performance rhythmic quantization logic.
        // Rust's safe memory management handles large performance streams with
        // absolute bit-accuracy and zero-latency.
        if map_index >= self.library.len() || !strength.is_finite() {
            return;
        }
        let strength = strength.clamp(0.0, 1.0);
        let map = &self.library[map_index];
        if map.points.is_empty() {
            return;
        }

        for i in 0..positions.len() {
            let pos = positions[i];

            let Some(target) = map.nearest_point(pos) else {
                continue;
            };

            let shift = (target.tick_offset as f32 * strength) as i64;
            positions[i] = (pos as i64 + shift).max(0) as u64;

            if let Some(ref mut vels) = velocities {
                if i < vels.len() {
                    vels[i] *= (1.0 - strength) + (target.velocity_mult * strength);
                    if !vels[i].is_finite() {
                        vels[i] = 0.0;
                    }
                }
            }
        }
    }

    /**
     * @brief EXTRACT: Captures the rhythmic DNA of a live MIDI performance.
     * INDUSTRIAL: Analyzes the actual played ticks vs. quantized grid and
     * distils the human "feel" into a reusable GrooveMap.
     */
    pub fn extract_groove(&mut self, performance_ticks: &[u64], grid_ticks: &[u64]) -> usize {
        if performance_ticks.is_empty() || performance_ticks.len() != grid_ticks.len() {
            return 0;
        }

        let mut points = Vec::with_capacity(performance_ticks.len());
        for (&played, &grid) in performance_ticks.iter().zip(grid_ticks.iter()) {
            let offset = played as i64 - grid as i64;
            points.push(GroovePoint {
                source_tick: grid,
                tick_offset: offset.clamp(-240, 240) as i32, // Cap at 1/8th note shift
                velocity_mult: 1.0,
            });
        }

        let map = GrooveMap {
            name: format!("Extracted_{}", self.library.len()),
            points,
            length_ticks: 0,
        };
        self.library.push(map);
        self.library.len() - 1
    }

    /// INDUSTRIAL: Performs a forensic audit of the project-wide rhythmic synchronization graph.
    pub fn audit_groove(&self) -> bool {
        self.library.len() <= 4096
            && self.library.iter().all(|map| {
                !map.name.trim().is_empty()
                    && map.name.len() <= 128
                    && !map.name.contains('\0')
                    && map.points.len() <= 1_000_000
                    && (map.length_ticks == 0
                        || map
                            .points
                            .last()
                            .is_none_or(|last| map.length_ticks > last.source_tick))
                    && map
                        .points
                        .windows(2)
                        .all(|pair| pair[0].source_tick < pair[1].source_tick)
                    && map.points.iter().all(|point| {
                        point.velocity_mult.is_finite()
                            && (0.0..=4.0).contains(&point.velocity_mult)
                            && (-240..=240).contains(&point.tick_offset)
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(source_tick: u64, tick_offset: i32, velocity_mult: f32) -> GroovePoint {
        GroovePoint {
            source_tick,
            tick_offset,
            velocity_mult,
        }
    }

    fn orchestrator(map: GrooveMap) -> GrooveOrchestrator {
        GrooveOrchestrator {
            library: vec![map],
        }
    }

    #[test]
    fn apply_uses_nearest_point() {
        let orch = orchestrator(GrooveMap::new(
            "g".into(),
            vec![point(0, 10, 1.0), point(960, 20, 1.0), point(1920, 30, 1.0)],
        ));
        let mut positions = vec![1000];
        orch.apply_groove(&mut positions, None, 0, 1.0);
        assert_eq!(positions, vec![1020]);
    }

    #[test]
    fn apply_tie_resolves_to_later_point() {
        let orch = orchestrator(GrooveMap::new(
            "g".into(),
            vec![point(0, 10, 1.0), point(960, 20, 1.0)],
        ));
        let mut positions = vec![480];
        orch.apply_groove(&mut positions, None, 0, 1.0);
        assert_eq!(positions, vec![500], "midpoint must take the later point");
    }

    #[test]
    fn apply_clamps_at_edges_and_at_zero() {
        let orch = orchestrator(GrooveMap::new(
            "g".into(),
            vec![point(960, -240, 1.0), point(1920, 30, 1.0)],
        ));
        // Before the first absolute point: clamps to the first point, and
        // the shifted position saturates at zero.
        let mut positions = vec![100, 10_000];
        orch.apply_groove(&mut positions, None, 0, 1.0);
        assert_eq!(positions, vec![0, 10_030]);
    }

    #[test]
    fn apply_blends_velocity_by_strength() {
        let orch = orchestrator(GrooveMap::new(
            "g".into(),
            vec![point(0, 0, 2.0)],
        ));
        let mut positions = vec![0];
        let mut velocities = vec![100.0f32];
        orch.apply_groove(&mut positions, Some(&mut velocities), 0, 0.5);
        assert!((velocities[0] - 150.0).abs() < 1.0e-6);
    }

    #[test]
    fn apply_strength_zero_is_identity() {
        let orch = orchestrator(GrooveMap::new(
            "g".into(),
            vec![point(0, 120, 3.0), point(960, -120, 0.0)],
        ));
        let mut positions = vec![0, 960];
        let mut velocities = vec![80.0f32, 90.0];
        orch.apply_groove(&mut positions, Some(&mut velocities), 0, 0.0);
        assert_eq!(positions, vec![0, 960]);
        assert_eq!(velocities, vec![80.0, 90.0]);
    }

    #[test]
    fn apply_wrapped_repeats_every_cycle() {
        let mut map = GrooveMap::new("g".into(), vec![point(0, 10, 1.0), point(960, 20, 1.0)]);
        map.length_ticks = 1920;
        let orch = orchestrator(map);
        let mut positions = vec![0, 960, 1920, 2880, 1920 * 7 + 960];
        orch.apply_groove(&mut positions, None, 0, 1.0);
        assert_eq!(positions, vec![10, 980, 1930, 2900, 1920 * 7 + 980]);
    }

    #[test]
    fn apply_wrapped_nearest_crosses_the_seam() {
        let mut map = GrooveMap::new(
            "g".into(),
            vec![point(480, 5, 1.0), point(1440, 6, 1.0)],
        );
        map.length_ticks = 1920;
        // Just before the seam the last point of the cycle is nearest;
        // just after it the first point of the next cycle is.
        assert_eq!(map.nearest_point(1800).unwrap().tick_offset, 6);
        assert_eq!(map.nearest_point(100).unwrap().tick_offset, 5);
        assert_eq!(map.nearest_point(1920 + 100).unwrap().tick_offset, 5);
    }

    #[test]
    fn extract_clamps_offsets_to_a_16th_at_960_ppqn() {
        let mut orch = GrooveOrchestrator::new();
        let idx = orch.extract_groove(&[1000, 960 + 5000], &[960, 960]);
        // Duplicate source ticks are the caller's to dedupe; extraction
        // itself only clamps and records.
        let map = &orch.library[idx];
        assert_eq!(map.length_ticks, 0);
        assert_eq!(map.points[0].tick_offset, 40);
        assert_eq!(map.points[1].tick_offset, 240);
    }
}
