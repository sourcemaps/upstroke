#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::{Boundary, Census, run_startup_census, view_path};
use super::helpers::{
    INC_1, INC_2, INC_3, Owner, POLICY_A, RecordingLiveness, fresh, scratch, shell_probe,
};
use crate::runner::container::intent::ContainerName;
use crate::runner::container::runtime::{
    ContainerRuntime, ContainerTrace, Liveness, QuestionBound,
};
use crate::runner::container::{DisposableDirView, RecordingHooks, write_intent};
use crate::topology::effects::ContainerSite;

fn real_docker_census_owners() -> (Owner, Owner) {
    const REAL_RUN_LIVE: &str = "01KZTREALLIVE00000000000AA";
    const REAL_RUN_DEAD: &str = "01KZTREALDEAD00000000000BB";
    let key = crate::runner::container::fake::slot_repo_key();
    (
        Owner::new(REAL_RUN_LIVE, INC_1, key),
        Owner::new(REAL_RUN_DEAD, INC_2, key),
    )
}

pub(super) fn the_gated_censuss_names_are_scoped_to_this_build_slot() {
    let (live, dead) = real_docker_census_owners();
    let names = [live.name(&shell_probe()), dead.name(&shell_probe())];
    let borrowed: Vec<&crate::runner::container::intent::ContainerName> = names.iter().collect();

    assert_ne!(
        names[0], names[1],
        "the two owners build one name, so the census creates one container and its \
         dead-versus-live comparison has nothing to compare"
    );
    assert!(
        crate::runner::container::fake::unscoped_names(&borrowed).is_empty(),
        "a name this test's pre-clean will kill is one another build slot's suite asks for too, \
         so the kill lands on that suite's live container: {:?}",
        crate::runner::container::fake::unscoped_names(&borrowed)
    );
}

pub(super) fn run_real_docker_census_reclaims_a_dead_owner_and_spares_a_live_one() {
    let trace = ContainerTrace::recording();
    let docker = match crate::runner::container::docker_gate(
        "real_docker_census_reclaims_a_dead_owner_and_spares_a_live_one",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => {
            assert_eq!(
                reason,
                crate::runner::container::fake::absent_reason(),
                "a Docker-gated test skipped for a reason the gate does not know about"
            );
            return;
        }
    };
    let image = ["alpine:3.20", "busybox:latest", "debian:stable-slim"]
        .into_iter()
        .find_map(|reference| docker.image_by_reference(reference).ok().flatten());
    let Some(image) = image else {
        assert!(
            std::env::var_os(crate::runner::container::fake::REQUIRE_DOCKER).is_none(),
            "UPSTROKE_REQUIRE_DOCKER is set and the runtime holds none of the images these \
             tests may use; they never pull (non_goals[1])"
        );
        return;
    };

    let tree = scratch("real-docker-census");
    let root = tree.path().to_path_buf();
    let (live, dead) = real_docker_census_owners();
    let liveness = RecordingLiveness::new();
    liveness.set_live(&live.run_dir);

    crate::runner::container::fake::preclean_names(
        docker.as_ref(),
        &DisposableDirView::new(ContainerTrace::off()),
        &root,
        &[&live.name(&shell_probe()), &dead.name(&shell_probe())],
    );

    let mut names = Vec::new();
    for owner in [&live, &dead] {
        let name = owner.name(&shell_probe());
        let record = owner.record(&shell_probe());
        let mut hooks = RecordingHooks::new(ContainerTrace::off());
        write_intent(
            &mut hooks,
            ContainerSite::WriteIntent,
            &root,
            &name,
            &record,
        )
        .expect("write the intent");
        let plan = crate::runner::container::LaunchPlan {
            private_root: root.clone(),
            name: name.clone(),
            invocation: shell_probe(),
            intent: record.clone(),
            spec: crate::runner::container::runtime::CreateSpec {
                name: name.as_str().to_owned(),
                image_id: image.id.clone(),
                labels: record.labels(&root),
                mounts: Vec::new(),
                env: Vec::new(),
                command: vec!["sleep".to_owned(), "120".to_owned()],
                workdir: None,
                read_only_root: true,
                user: None,
                open_stdin: false,
            },
            view: crate::runner::container::GitViewRequest {
                path: view_path(&root, &name),
                workspace: root.clone(),
                head: None,
            },
        };
        let view = DisposableDirView::new(ContainerTrace::off());
        let mut hooks = RecordingHooks::new(ContainerTrace::off());
        crate::runner::container::launch(&mut hooks, docker.as_ref(), &view, &plan)
            .expect("launch a real container from the recorded image id");
        names.push(name);
    }

    let view = DisposableDirView::new(trace.clone());
    let mut hooks = RecordingHooks::new(trace.clone());
    let start = fresh(INC_3);
    let outcome = run_startup_census(
        &mut hooks,
        &Census {
            private_root: &root,
            start: &start,
            runtime: docker.as_ref(),
            liveness: &liveness,
            view: &view,
        },
    );

    let cleanup = |name: &ContainerName| {
        let view = DisposableDirView::new(ContainerTrace::off());
        let mut hooks = RecordingHooks::new(ContainerTrace::off());
        let _ = crate::runner::container::reclaim(
            &mut hooks,
            docker.as_ref(),
            &view,
            &root,
            name,
            Some(&view_path(&root, name)),
        );
    };
    let report = match &outcome {
        Ok(complete) => complete.report().clone(),
        Err(error) => {
            for name in &names {
                cleanup(name);
            }
            panic!("the census refused against real Docker: {error}");
        }
    };
    let live_name = names[0].clone();
    let dead_name = names[1].clone();
    let live_still_there = docker
        .observe(live_name.as_str(), QuestionBound::Runtime)
        .expect("observe the live owner's container");
    let dead_gone = docker
        .observe(dead_name.as_str(), QuestionBound::Runtime)
        .expect("observe the dead owner's container");
    for name in &names {
        cleanup(name);
    }

    assert_eq!(report.reclaimed.len(), 1, "{report:#?}");
    assert_eq!(report.reclaimed[0].name, dead_name);
    assert_eq!(
        report.reclaimed[0].boundary,
        Boundary::FromIntent(POLICY_A.to_owned())
    );
    assert_eq!(report.untouched.len(), 1);
    assert_eq!(report.untouched[0].name, live_name);
    assert_eq!(
        dead_gone,
        Liveness::Gone,
        "the real runtime still holds the dead owner's container"
    );
    assert_eq!(
        live_still_there,
        Liveness::Running,
        "a live owner's real container was stopped by a foreign census"
    );
}
