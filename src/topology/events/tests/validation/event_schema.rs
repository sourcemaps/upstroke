use super::*;

const FROZEN_VOCABULARY: [(&str, bool); 27] = [
    ("run_started", true),
    ("run_resumed", true),
    ("task_spawned", true),
    ("task_dispatched", true),
    ("attempt_started", true),
    ("attempt_finished", true),
    ("attempt_interrupted", true),
    ("generation_closed", true),
    ("defer_wait_elapsed", true),
    ("candidate_prepared", true),
    ("task_candidate_created", true),
    ("merge_verification_started", true),
    ("merge_verification_unavailable", true),
    ("merge_verification_interrupted", true),
    ("merge_prepared", true),
    ("merge_rejected", true),
    ("task_merged", true),
    ("question_raised", true),
    ("question_answered", true),
    ("budget_exceeded", true),
    ("run_finished", true),
    ("capacity_snapshot", false),
    ("pool_exhausted", false),
    ("design_defect", false),
    ("merge_verification_charged", true),
    ("plan_amended", true),
    ("attempt_charged", true),
];

pub(super) fn run_the_vocabulary_and_its_transaction_class_match_a_test_owned_frozen_table() {
    assert_eq!(
        TOPOLOGY_EVENT_KINDS.len(),
        FROZEN_VOCABULARY.len(),
        "the vocabulary changed size"
    );
    for (index, (tag, transactional)) in FROZEN_VOCABULARY.iter().enumerate() {
        assert_eq!(
            &TOPOLOGY_EVENT_KINDS[index], tag,
            "position {index} of the declared vocabulary"
        );
        let body = &every_kind()[index];
        assert_eq!(&body.kind(), tag, "position {index} reports another tag");
        assert_eq!(
            body.is_transaction(),
            *transactional,
            "{tag} is on the wrong side of the transaction boundary"
        );
    }
    let informational: Vec<&str> = FROZEN_VOCABULARY
        .iter()
        .filter(|(_, transactional)| !transactional)
        .map(|(tag, _)| *tag)
        .collect();
    assert_eq!(
        informational,
        vec!["capacity_snapshot", "pool_exhausted", "design_defect"],
        "the lenient class is exactly these three by name"
    );
    assert_eq!(
        FROZEN_VOCABULARY
            .iter()
            .filter(|(_, transactional)| *transactional)
            .count(),
        TOPOLOGY_TRANSACTION_KINDS
    );
}

pub(super) fn run_the_run_started_this_module_writes_is_the_header_the_probe_reads() {
    use crate::topology::schema::{
        LogHeader, ReaderSelection, TopologyActivation, max_readable_schema, probe_header,
        select_reader_with,
    };

    let plan = sample_plan();
    let event = TopologyEvent {
        ts: "2026-08-17T03:04:05.678Z".to_owned(),
        body: TopologyEventBody::RunStarted {
            data: Box::new(run_started(&plan)),
        },
    };
    let mut bytes = serde_json::to_vec(&event).expect("serialize");
    bytes.push(b'\n');

    assert_eq!(
        probe_header(&bytes),
        Ok(LogHeader {
            event: "run_started".to_owned(),
            schema: TOPOLOGY_SCHEMA,
        }),
        "the header this module writes is not the header the probe reads"
    );
    assert_eq!(
        select_reader_with(&bytes, max_readable_schema(TopologyActivation::Active)),
        Ok(ReaderSelection::Topology)
    );
    assert!(select_reader_with(&bytes, max_readable_schema(TopologyActivation::Inactive)).is_err());

    let torn = &bytes[..bytes.len() - 1];
    assert!(probe_header(torn).is_err());
}

pub(super) fn run_the_run_header_records_each_resource_identity_in_its_own_slot() {
    let plan = sample_plan();
    let started = run_started(&plan);
    let identities = [
        started.integration_ref.as_str(),
        started.base_sha.as_str(),
        started.execution_root.as_str(),
        started.private_dir.as_str(),
        started.branch.as_str(),
        started.run_id.as_str(),
    ];
    let mut distinct: Vec<&str> = identities.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        identities.len(),
        "two resource identities share a value, so a projection that read \
         the wrong one would still agree with itself"
    );
    let independent = [
        started.integration_ref.as_str(),
        started.base_sha.as_str(),
        started.execution_root.as_str(),
        started.private_dir.as_str(),
    ];
    for (outer, first) in independent.iter().enumerate() {
        for (inner, second) in independent.iter().enumerate() {
            assert!(
                outer == inner || !first.contains(second),
                "identity {inner} is contained in identity {outer}"
            );
        }
    }
}

pub(super) fn run_a_topology_schema_is_exactly_four_and_nothing_near_it() {
    let plan = sample_plan();
    let mut topology = 0_u32;
    for schema in [0, 1, 2, 3, 4, 5, 6, 7, 99, 255, 256, u32::MAX] {
        let mut started = run_started(&plan);
        started.schema = schema;
        let is_topology = started.is_topology_schema();
        assert_eq!(
            is_topology,
            schema == TOPOLOGY_SCHEMA,
            "schema {schema} was classified as topology = {is_topology}"
        );
        if is_topology {
            topology += 1;
        }
    }
    assert_eq!(
        topology, 1,
        "exactly one schema in the domain is the topology"
    );
}
