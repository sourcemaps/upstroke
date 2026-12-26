use std::path::PathBuf;

use super::*;
use crate::engine::topology::identity::is_slotted;
use crate::engine::topology::scaffold::SlotLimitsOf;

#[cfg(test)]
mod aliasing_and_duplicates;
#[cfg(test)]
mod deadlock_freedom;
#[cfg(test)]
mod provisional_and_projections;
#[cfg(test)]
mod runtime_pools_and_containers;
#[cfg(test)]
mod termination_and_finalization;
#[cfg(test)]
mod tracing;

const STEPS: usize = 256;

const G6_EXPORT: &str = "UPSTROKE_G6_EXPORT";

fn export(kind: &str, value: &serde_json::Value) {
    let Ok(dir) = crate::util::test_ambient::env_var(G6_EXPORT) else {
        return;
    };
    let thread = std::thread::current();
    let test = thread
        .name()
        .and_then(|name| name.rsplit("::").next())
        .unwrap_or("unnamed");
    let path = PathBuf::from(dir).join(kind).join(format!("{test}.json"));
    let json = serde_json::to_vec_pretty(value).expect("an export serializes");
    crate::workspace_manager::fixture::write_file(&path, &json);
}

fn digest(text: &str) -> String {
    use sha2::Digest;
    format!("{:x}", sha2::Sha256::digest(text.as_bytes()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Adverse {
    Seeded,
    Newest,
    Oldest,
    AgentsLast,
}

impl Adverse {
    const fn name(self) -> &'static str {
        match self {
            Self::Seeded => "seeded",
            Self::Newest => "newest-granted-first",
            Self::Oldest => "oldest-granted-first",
            Self::AgentsLast => "gates-first-agents-last",
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Point {
    invoking: Vec<InvocationId>,
    provisional: u32,
    peak: usize,
    discarded: u32,
    duplicates: u32,
    injected: usize,
}

type Inject<'r> =
    Box<dyn FnMut(&Quiescent<'_>, &[InvocationId], &mut Seeded) -> Option<ToCoordinator> + 'r>;

type Watch<'r> = Box<dyn FnMut(&Quiescent<'_>) + 'r>;

struct Interleaver<'r> {
    runner: &'r RecordingRunner,
    order: Seeded,
    adverse: Adverse,
    dice: Seeded,
    inject: Option<Inject<'r>>,
    watch: Option<Watch<'r>>,
    granted: Vec<InvocationId>,
    released: Vec<InvocationId>,
    points: Vec<Point>,
    injected: usize,
}

impl<'r> Interleaver<'r> {
    fn new(runner: &'r RecordingRunner, seed: u64, adverse: Adverse) -> Self {
        runner.enter_late();
        Self {
            runner,
            order: Seeded(seed),
            adverse,
            dice: Seeded(seed ^ 0xD1CE_D1CE),
            inject: None,
            watch: None,
            granted: Vec::new(),
            released: Vec::new(),
            points: Vec::new(),
            injected: 0,
        }
    }

    fn injecting(mut self, inject: Inject<'r>) -> Self {
        self.inject = Some(inject);
        self
    }

    fn watching(mut self, watch: Watch<'r>) -> Self {
        self.watch = Some(watch);
        self
    }

    fn choose(&mut self, invoking: &[InvocationId]) -> Option<InvocationId> {
        let mut sorted = invoking.to_vec();
        sorted.sort();
        match self.adverse {
            Adverse::Seeded => {
                let index = self.order.below(sorted.len());
                sorted.get(index).cloned()
            }
            Adverse::Newest => self
                .granted
                .iter()
                .rev()
                .find(|granted| invoking.contains(granted))
                .cloned(),
            Adverse::Oldest => self
                .granted
                .iter()
                .find(|granted| invoking.contains(granted))
                .cloned(),
            Adverse::AgentsLast => sorted
                .iter()
                .find(|held| !is_slotted(held))
                .or_else(|| sorted.last())
                .cloned(),
        }
    }
}

impl Quiescence for Interleaver<'_> {
    fn granted(&mut self, invocation: &InvocationId) {
        assert!(
            self.runner.admit(invocation, BOUND),
            "`{invocation}` was granted and did not reach the runner within {BOUND:?}"
        );
        self.granted.push(invocation.clone());
    }

    fn quiescent(&mut self, view: &Quiescent<'_>) -> Release {
        for invocation in &view.invoking {
            assert!(
                self.runner.inside(invocation),
                "`{invocation}` is granted and not inside the runner at a quiescent point"
            );
        }
        self.points.push(Point {
            invoking: view.invoking.clone(),
            provisional: view.run.entitlements_held(),
            peak: view.run.reservations_peak(),
            discarded: view.run.discarded(),
            duplicates: view.run.broker_duplicates(),
            injected: self.injected,
        });
        if let Some(watch) = self.watch.as_mut() {
            watch(view);
        }
        if self.points.len() > STEPS {
            return Release::Nothing;
        }
        let roll = self.dice.below(4);
        if roll == 0 {
            if let Some(inject) = self.inject.as_mut() {
                if let Some(message) = inject(view, &self.released, &mut self.dice) {
                    if view.injector.inject(message) {
                        self.injected += 1;
                        return Release::Injected;
                    }
                }
            }
        }
        match self.choose(&view.invoking) {
            Some(invocation) => {
                self.runner
                    .release(&invocation, BOUND)
                    .unwrap_or_else(|error| panic!("releasing `{invocation}`: {error}"));
                self.released.push(invocation.clone());
                Release::Invocation(invocation)
            }
            None => Release::Nothing,
        }
    }
}

fn mixed() -> [WideTask; 4] {
    [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
        WideTask::independent("gamma"),
        WideTask::after("delta", &["alpha"]),
    ]
}

const BETA_RETRIES: [(u32, u32); 1] = [(1, 1)];

fn two_reviewers() -> WidePlans {
    WidePlans {
        reviewers: 2,
        verify_reviewers: 2,
        ..WidePlans::default()
    }
}

fn run_id_of(wide: &Wide) -> String {
    wide.run.fold().started().expect("started").run_id.clone()
}

struct Shape<'a> {
    tag: String,
    tasks: &'a [WideTask],
    plans: WidePlans,
    runner: RecordingRunner,
    limits: SlotLimitsOf,
}

impl<'a> Shape<'a> {
    fn of(tag: String, tasks: &'a [WideTask], plans: WidePlans, runner: RecordingRunner) -> Self {
        Self {
            tag,
            tasks,
            plans,
            runner,
            limits: SlotLimitsOf::Defaulted,
        }
    }

    const fn limited(mut self, limits: SlotLimitsOf) -> Self {
        self.limits = limits;
        self
    }
}

struct SeededRun {
    wide: Wide,
    released: Vec<InvocationId>,
    points: Vec<Point>,
    injected: usize,
    outcome: Result<Progress, UpstrokeError>,
}

fn seeded_run(
    shape: Shape<'_>,
    seed: u64,
    adverse: Adverse,
    inject: Option<Inject<'static>>,
) -> SeededRun {
    let Shape {
        tag,
        tasks,
        plans,
        runner,
        limits,
    } = shape;
    let mut wide = Wide::started_with(&tag, tasks, 3, plans, runner);
    let double = std::sync::Arc::clone(&wide.env.runner);
    let mut interleaver = Interleaver::new(&double, seed, adverse);
    if let Some(inject) = inject {
        interleaver = interleaver.injecting(inject);
    }
    let mut hooks = wide.env.hooks();
    let pipelines = wide.env.pipelines_limited(limits);
    let outcome = wide.run.run_concurrently(
        &wide.env.seams(),
        &pipelines,
        &mut hooks,
        Some(&mut interleaver),
    );
    let Interleaver {
        released,
        points,
        injected,
        ..
    } = interleaver;
    SeededRun {
        wide,
        released,
        points,
        injected,
        outcome,
    }
}

#[test]
fn seeded_runs_alias_no_task_generation_attempt_invocation_snapshot_ref_pin_sequence_or_queue_position()
 {
    aliasing_and_duplicates::run_seeded_runs_alias_no_task_generation_attempt_invocation_snapshot_ref_pin_sequence_or_queue_position();
}

#[test]
fn injected_duplicates_at_seeded_points_release_nothing_twice_and_change_nothing_durable() {
    aliasing_and_duplicates::run_injected_duplicates_at_seeded_points_release_nothing_twice_and_change_nothing_durable();
}

#[test]
fn every_provisional_reservation_converts_at_its_first_append_under_seeded_permutations() {
    provisional_and_projections::run_every_provisional_reservation_converts_at_its_first_append_under_seeded_permutations();
}

#[test]
fn a_chain_projects_at_width_three_as_at_width_one_under_every_seed() {
    provisional_and_projections::run_a_chain_projects_at_width_three_as_at_width_one_under_every_seed();
}

#[test]
fn independent_tasks_project_identically_per_key_under_every_seed_and_report_it() {
    provisional_and_projections::run_independent_tasks_project_identically_per_key_under_every_seed_and_report_it();
}

#[test]
fn reduced_limits_and_adverse_completion_orders_reach_run_finished_within_the_step_bound() {
    deadlock_freedom::run_reduced_limits_and_adverse_completion_orders_reach_run_finished_within_the_step_bound();
}

#[test]
fn a_scheduler_that_stops_releasing_ends_the_run_as_stuck_rather_than_hanging() {
    deadlock_freedom::run_a_scheduler_that_stops_releasing_ends_the_run_as_stuck_rather_than_hanging();
}

#[test]
fn runtime_pool_same_agent_and_pool_with_opposing_limits_serialize_on_the_binding_limit() {
    runtime_pools_and_containers::run_runtime_pool_same_agent_and_pool_with_opposing_limits_serialize_on_the_binding_limit();
}

#[test]
fn runtime_pool_two_agents_with_their_own_pools_run_in_parallel() {
    runtime_pools_and_containers::run_runtime_pool_two_agents_with_their_own_pools_run_in_parallel(
    );
}

#[test]
fn runtime_pool_an_agent_without_a_pool_takes_its_agent_slot_only() {
    runtime_pools_and_containers::run_runtime_pool_an_agent_without_a_pool_takes_its_agent_slot_only();
}

#[test]
fn runtime_pool_gate_invocations_register_without_slots_while_every_slot_is_held() {
    runtime_pools_and_containers::run_runtime_pool_gate_invocations_register_without_slots_while_every_slot_is_held();
}

#[test]
fn runtime_pool_agent_probes_take_and_release_their_pair_at_preflight_before_admission() {
    runtime_pools_and_containers::run_runtime_pool_agent_probes_take_and_release_their_pair_at_preflight_before_admission();
}

#[test]
fn seeded_contained_runs_never_reuse_a_container_name_intent_or_view() {
    runtime_pools_and_containers::run_seeded_contained_runs_never_reuse_a_container_name_intent_or_view();
}

#[test]
fn a_halt_under_every_seed_interrupts_exactly_what_is_in_flight_and_ends_halted() {
    termination_and_finalization::run_a_halt_under_every_seed_interrupts_exactly_what_is_in_flight_and_ends_halted();
}

#[test]
fn a_budget_stop_under_every_seed_drains_without_cancelling_and_ends_budget_exceeded() {
    termination_and_finalization::run_a_budget_stop_under_every_seed_drains_without_cancelling_and_ends_budget_exceeded();
}

#[test]
#[ignore = "spawned by the four parts of the width-3 finalization kill matrices (ST-18)"]
fn finalization_kill_child_at_width_three() {
    termination_and_finalization::run_finalization_kill_child_at_width_three();
}

#[test]
fn a_concurrent_complete_run_finalizes_through_the_frozen_finalization_and_converges_after_a_kill_at_every_cell_even_cells()
 {
    termination_and_finalization::finalization_kill_matrix(
        false,
        termination_and_finalization::Parity::Even,
    );
}

#[test]
fn a_concurrent_complete_run_finalizes_through_the_frozen_finalization_and_converges_after_a_kill_at_every_cell_odd_cells()
 {
    termination_and_finalization::finalization_kill_matrix(
        false,
        termination_and_finalization::Parity::Odd,
    );
}

#[test]
fn a_concurrent_halted_run_finalizes_through_the_frozen_finalization_and_converges_after_a_kill_at_every_cell_even_cells()
 {
    termination_and_finalization::finalization_kill_matrix(
        true,
        termination_and_finalization::Parity::Even,
    );
}

#[test]
fn a_concurrent_halted_run_finalizes_through_the_frozen_finalization_and_converges_after_a_kill_at_every_cell_odd_cells()
 {
    termination_and_finalization::finalization_kill_matrix(
        true,
        termination_and_finalization::Parity::Odd,
    );
}
