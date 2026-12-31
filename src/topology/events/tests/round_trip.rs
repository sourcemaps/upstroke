use super::*;
use crate::topology::fold::{FoldError, TopologyFold};

#[test]
fn every_kind_is_represented_exactly_once_and_the_list_agrees() {
    let events = every_kind();
    let kinds: Vec<&str> = events.iter().map(TopologyEventBody::kind).collect();
    assert_eq!(kinds, TOPOLOGY_EVENT_KINDS.to_vec());
    assert_eq!(events.len(), TOPOLOGY_EVENT_KINDS.len());

    let mut sorted = kinds.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), kinds.len(), "a tag is used by two variants");

    let transactions = events.iter().filter(|body| body.is_transaction()).count();
    assert_eq!(transactions, TOPOLOGY_TRANSACTION_KINDS);
    assert_eq!(
        events.len() - transactions,
        3,
        "the informational class is capacity_snapshot, pool_exhausted, design_defect"
    );
}

#[test]
fn the_wire_tag_of_every_event_is_the_kind_it_reports() {
    for body in every_kind() {
        let value = payload_of(&body);
        let tag = value
            .get("event")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("{} has no tag", body.kind()));
        assert_eq!(tag, body.kind());
        assert!(
            TOPOLOGY_EVENT_KINDS.contains(&tag),
            "{tag} is not in the declared vocabulary"
        );
    }
}

#[test]
fn every_event_round_trips_through_json_unchanged() {
    for body in every_kind() {
        let event = TopologyEvent {
            ts: "2026-08-17T03:04:05.678Z".to_owned(),
            body,
        };
        let json = serde_json::to_string(&event).expect("serialize");
        let back: TopologyEvent = serde_json::from_str(&json)
            .unwrap_or_else(|error| panic!("{}: {error}", event.body.kind()));
        assert_eq!(back, event, "{}", event.body.kind());
    }
}

#[test]
fn the_envelope_is_a_timestamp_a_tag_and_a_payload_and_nothing_else() {
    for body in every_kind() {
        let value = payload_of(&body);
        let object = value.as_object().expect("object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["data", "event", "ts"], "{}", body.kind());
    }
}

#[test]
fn a_transaction_refuses_an_unknown_field_and_an_informational_record_ignores_it() {
    for body in every_kind() {
        let mut value = payload_of(&body);
        value
            .get_mut("data")
            .and_then(serde_json::Value::as_object_mut)
            .unwrap_or_else(|| panic!("{} has no payload object", body.kind()))
            .insert(
                "Ünknown Field  ".to_owned(),
                serde_json::Value::from("injected"),
            );
        let parsed = serde_json::from_value::<TopologyEvent>(value);
        assert_eq!(
            parsed.is_err(),
            body.is_transaction(),
            "{} accepted/refused an unknown field against its class",
            body.kind()
        );
    }
}

#[test]
fn a_question_answered_transaction_refuses_an_attribution_key() {
    let canonical = every_kind()
        .iter()
        .zip(canonical_events())
        .find(|(body, _)| body.kind() == "question_answered")
        .map(|(_, canonical)| canonical)
        .expect("the corpus has a question_answered payload");
    serde_json::from_value::<TopologyEvent>(canonical.clone())
        .expect("the canonical question_answered decodes before anything is added");

    for (key, value) in [
        ("attribution", serde_json::Value::from("design_defect")),
        ("attribution", serde_json::Value::from("discovered_hole")),
        ("citation", serde_json::Value::from("§5 objective 2")),
    ] {
        let mut on_the_payload = canonical.clone();
        on_the_payload["data"][key] = value.clone();
        let refused = serde_json::from_value::<TopologyEvent>(on_the_payload)
            .expect_err("the transaction takes no attribution");
        assert_eq!(
            refused.to_string(),
            format!(
                "unknown field `{key}`, expected one of `key`, `question`, `answer`, `via`, \
                 `text`"
            ),
            "on the payload"
        );

        let mut on_the_answer = canonical.clone();
        on_the_answer["data"]["answer"][key] = value;
        let refused = serde_json::from_value::<TopologyEvent>(on_the_answer)
            .expect_err("the answer takes no attribution either");
        assert_eq!(
            refused.to_string(),
            format!("unknown field `{key}`, expected `option_index` or `binding_override`"),
            "on the answer"
        );
    }
}

fn object_paths(value: &serde_json::Value, at: Vec<String>, found: &mut Vec<Vec<String>>) {
    match value {
        serde_json::Value::Object(map) => {
            found.push(at.clone());
            for (key, child) in map {
                let mut deeper = at.clone();
                deeper.push(key.clone());
                object_paths(child, deeper, found);
            }
        }
        serde_json::Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                let mut deeper = at.clone();
                deeper.push(format!("[{index}]"));
                object_paths(child, deeper, found);
            }
        }
        _ => {}
    }
}

fn walk<'a>(
    value: &'a mut serde_json::Value,
    path: &[String],
) -> Option<&'a mut serde_json::Value> {
    let mut cursor = value;
    for step in path {
        cursor = match step.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            Some(index) => cursor.get_mut(index.parse::<usize>().ok()?)?,
            None => cursor.get_mut(step)?,
        };
    }
    Some(cursor)
}

fn is_informational_payload(kind: &str, path: &[String]) -> bool {
    matches!(
        kind,
        "capacity_snapshot" | "pool_exhausted" | "design_defect"
    ) && path.first().is_some_and(|step| step == "data")
}

fn is_open_map(path: &[String]) -> bool {
    path.last().is_some_and(|step| step == "credential_volumes")
}

fn embeds_a_legacy_record(path: &[String]) -> bool {
    const ROOTS: [&[&str]; 11] = [
        &["data", "gate_cmds"],
        &["data", "chains"],
        &["data", "effort_policy"],
        &["data", "reviews"],
        &["data", "record"],
        &["data", "attempt"],
        &["data", "verification", "reviews"],
        &["data", "spawn", "entry", "ladder", "effort"],
        &["data", "spawn", "entry", "reviews", "primary"],
        &["data", "spawn", "entry", "reviews", "alternative"],
        &["data", "spawn", "entry", "reviews", "second_opinion"],
    ];
    ROOTS.iter().any(|root| {
        let under_repair = path.first().is_some_and(|step| step == "data")
            && path.get(1).is_some_and(|step| step == "repair")
            && root.get(1).is_some_and(|step| *step == "spawn");
        let rooted: Vec<&str> = if under_repair {
            let mut rewritten = vec!["data", "spawn"];
            rewritten.extend(path.iter().skip(2).map(String::as_str));
            rewritten
        } else {
            path.iter().map(String::as_str).collect()
        };
        rooted.len() >= root.len() && &rooted[..root.len()] == *root
    })
}

#[test]
fn an_unknown_field_is_refused_at_every_object_boundary_of_every_transaction() {
    let mut visited = 0_usize;
    let mut lenient = 0_usize;
    for (body, canonical) in every_kind().iter().zip(canonical_events()) {
        let kind = body.kind();
        let mut paths = Vec::new();
        object_paths(&canonical, Vec::new(), &mut paths);
        assert!(
            paths.len() > 1,
            "{kind} has no nested object to inject into"
        );
        for path in paths {
            if is_open_map(&path) {
                continue;
            }
            let mut value = canonical.clone();
            walk(&mut value, &path)
                .and_then(serde_json::Value::as_object_mut)
                .unwrap_or_else(|| panic!("{kind} {path:?} is not an object"))
                .insert(
                    "Ünknown Field  ".to_owned(),
                    serde_json::Value::from("injected"),
                );
            let refused = serde_json::from_value::<TopologyEvent>(value).is_err();
            let expected = !is_informational_payload(kind, &path);
            assert_eq!(
                refused, expected,
                "{kind} at {path:?}: refused={refused}, required={expected}"
            );
            visited += 1;
            if !expected {
                lenient += 1;
            }
        }
    }
    assert_eq!(
        visited, 141,
        "the corpus covers a different number of object boundaries than it did"
    );
    assert_eq!(
        lenient, 4,
        "the lenient boundaries are the three informational payloads plus \
         capacity_snapshot's one pool object"
    );
}

#[test]
fn a_record_reused_from_the_legacy_schemas_is_read_strictly_inside_a_transaction() {
    let finished = AttemptFinished4 {
        key: task_key(5),
        generation: GenerationId(2),
        attempt: AttemptNumber(3),
        record: Box::new(attempt_record()),
        settlement: AttemptSettlement::Closed {
            transition: SettlementTransition::Retry,
            lease: LeaseDisposition::PredictedRetained,
        },
    };
    let mut value = payload_of(&TopologyEventBody::AttemptFinished {
        data: Box::new(finished),
    });
    value["data"]["record"]
        .as_object_mut()
        .expect("legacy record")
        .insert("future_column".to_owned(), serde_json::Value::from(1));
    assert!(
        serde_json::from_value::<TopologyEvent>(value).is_err(),
        "a schema-4 transaction accepted an unknown field in an embedded legacy record"
    );

    let mut legacy = serde_json::to_value(attempt_record()).expect("serialize");
    legacy
        .as_object_mut()
        .expect("object")
        .insert("future_column".to_owned(), serde_json::Value::from(1));
    assert!(
        serde_json::from_value::<AttemptRecord>(legacy).is_ok(),
        "tightening reached the legacy decoder"
    );
}

#[test]
fn a_known_null_survives_the_strict_door_and_an_unknown_null_does_not() {
    let mut record = serde_json::to_value(attempt_record()).expect("serialize");
    let object = record.as_object_mut().expect("object");
    object.insert("cost_usd".to_owned(), serde_json::Value::Null);
    object.insert("session_id".to_owned(), serde_json::Value::Null);
    let mut value = payload_of(&TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key: task_key(5),
            generation: GenerationId(2),
            attempt: AttemptNumber(3),
            record: Box::new(attempt_record()),
            settlement: AttemptSettlement::Closed {
                transition: SettlementTransition::Succeeded,
                lease: LeaseDisposition::PredictedReleased,
            },
        }),
    });
    value["data"]["record"] = record.clone();
    let parsed: TopologyEvent =
        serde_json::from_value(value.clone()).expect("an explicit null is a known value");
    let TopologyEventBody::AttemptFinished { data } = parsed.body else {
        unreachable!("built as an attempt_finished")
    };
    assert_eq!(data.record.cost_usd, None);
    assert_eq!(data.record.session_id, None);

    value["data"]["record"]
        .as_object_mut()
        .expect("object")
        .insert("future_column".to_owned(), serde_json::Value::Null);
    assert!(serde_json::from_value::<TopologyEvent>(value).is_err());
}

#[test]
fn every_required_payload_field_is_refused_when_it_is_absent() {
    let mut deletions = 0_usize;
    for (body, canonical) in every_kind().iter().zip(canonical_events()) {
        let kind = body.kind();
        if !body.is_transaction() {
            continue;
        }
        let mut paths = Vec::new();
        object_paths(&canonical, Vec::new(), &mut paths);
        for path in paths {
            if is_open_map(&path) || embeds_a_legacy_record(&path) {
                continue;
            }
            let keys: Vec<String> = {
                let mut probe = canonical.clone();
                walk(&mut probe, &path)
                    .and_then(|node| node.as_object().cloned())
                    .unwrap_or_else(|| panic!("{kind} {path:?}"))
                    .into_iter()
                    .filter(|(_, value)| !value.is_null())
                    .map(|(key, _)| key)
                    .collect()
            };
            for key in keys {
                let mut value = canonical.clone();
                walk(&mut value, &path)
                    .and_then(serde_json::Value::as_object_mut)
                    .expect("object")
                    .remove(&key)
                    .expect("present");
                assert!(
                    serde_json::from_value::<TopologyEvent>(value).is_err(),
                    "{kind} was accepted without {path:?}.{key}"
                );
                deletions += 1;
            }
        }
    }
    assert_eq!(
        deletions, 406,
        "the corpus requires a different number of fields than it did"
    );
}

#[test]
fn an_attempt_charge_reads_a_null_price_and_refuses_a_missing_one() {
    let canonical = every_kind()
        .iter()
        .zip(canonical_events())
        .find(|(body, _)| body.kind() == "attempt_charged")
        .map(|(_, canonical)| canonical)
        .expect("the corpus has an attempt_charged payload");

    let mut unpriced = canonical.clone();
    unpriced["data"]["cost_usd"] = serde_json::Value::Null;
    let read: TopologyEvent =
        serde_json::from_value(unpriced.clone()).expect("a null worker price is a known value");
    let TopologyEventBody::AttemptCharged { data } = &read.body else {
        panic!("not an attempt_charged: {}", read.body.kind());
    };
    assert_eq!(data.cost_usd, None);
    assert_eq!(
        serde_json::to_value(&read).expect("serialize"),
        unpriced,
        "a null price is written back as a null, not left out"
    );

    for key in ["cost_usd", "reviews"] {
        let mut missing = canonical.clone();
        missing["data"]
            .as_object_mut()
            .expect("a payload object")
            .remove(key)
            .expect("present");
        assert!(
            serde_json::from_value::<TopologyEvent>(missing).is_err(),
            "an attempt_charged without `{key}` was read"
        );
    }

    let mut widened = canonical;
    widened["data"]["reviews"][0]["future_column"] = serde_json::Value::from(1);
    assert!(
        serde_json::from_value::<TopologyEvent>(widened).is_err(),
        "a review pass inside a charge is read as strictly as any schema-4 list"
    );
}

#[test]
fn a_runner_record_differs_in_the_field_that_moved_and_no_other() {
    let cases: Vec<(RunnerField, MoveRunner)> = vec![
        (RunnerField::Kind, |policy| {
            policy.kind = RunnerKind::Host;
        }),
        (RunnerField::Policy, |policy| {
            policy.policy = RunnerContract::HostV1;
        }),
        (RunnerField::ImageReference, |policy| {
            if let Some(image) = policy.image.as_mut() {
                image.reference = "ghcr.io/Example-Org/upstroke-Runner:v2.2".to_owned();
            }
        }),
        (RunnerField::ImageId, |policy| {
            if let Some(image) = policy.image.as_mut() {
                image.id =
                    "sha256:00000000000000000000000000000000000000000000000000000000deadbeef"
                        .to_owned();
            }
        }),
        (RunnerField::ImageDigest, |policy| {
            if let Some(image) = policy.image.as_mut() {
                image.digest = None;
            }
        }),
        (RunnerField::ImagePresence, |policy| {
            policy.image = None;
        }),
        (RunnerField::CredentialVolumes, |policy| {
            policy.credential_volumes = Some(volumes(&[
                ("zeta-agent", "upstroke-creds-Zeta"),
                ("alpha-agent", "upstroke-creds-ALPHA  "),
                ("mid-agent", "upstroke-creds-Mid"),
            ]));
        }),
        (RunnerField::Mounts, |policy| {
            policy.mounts = mounted_runner().mounts;
        }),
    ];

    let base = container_runner();
    assert_eq!(base.difference(&base.clone()), None);
    assert_eq!(base, base.clone());

    for (field, moved) in cases {
        let mut other = base.clone();
        moved(&mut other);
        assert_ne!(other, base, "moving {field} left the record equal");
        assert_eq!(
            base.difference(&other),
            Some(field),
            "moving {field} was reported as something else"
        );
        assert_eq!(other.difference(&base), Some(field));
    }
}

#[test]
fn the_first_difference_reported_is_the_most_structural_one() {
    let base = container_runner();
    let mut wholly_different = host_runner();
    wholly_different.image = base.image.clone();
    assert_eq!(base.difference(&wholly_different), Some(RunnerField::Kind));

    let mut policy_only = base.clone();
    policy_only.policy = RunnerContract::HostV1;
    if let Some(image) = policy_only.image.as_mut() {
        image.id = "sha256:different".to_owned();
    }
    assert_eq!(base.difference(&policy_only), Some(RunnerField::Policy));
}

#[test]
fn a_credential_volume_set_is_a_set_and_not_an_ordered_list() {
    let forwards = container_runner();
    let mut backwards = container_runner();
    backwards.credential_volumes = Some(volumes(&[
        ("alpha-agent", "upstroke-creds-ALPHA  "),
        ("zeta-agent", "upstroke-creds-Zeta"),
    ]));
    assert_eq!(forwards.difference(&backwards), None);
    assert_eq!(forwards, backwards);

    for changed in [
        volumes(&[
            ("zeta-agent", "upstroke-creds-Zeta"),
            ("alpha-agent", "upstroke-creds-ALPHA  "),
            ("mid-agent", "upstroke-creds-Mid"),
        ]),
        volumes(&[("zeta-agent", "upstroke-creds-Zeta")]),
        volumes(&[
            ("zeta-agent", "upstroke-creds-Zeta"),
            ("alpha-agent", "upstroke-creds-alpha"),
        ]),
        BTreeMap::new(),
    ] {
        let mut other = container_runner();
        other.credential_volumes = Some(changed);
        assert_eq!(
            forwards.difference(&other),
            Some(RunnerField::CredentialVolumes)
        );
    }

    let mut empty = container_runner();
    empty.credential_volumes = Some(BTreeMap::new());
    let mut absent = container_runner();
    absent.credential_volumes = None;
    assert_eq!(
        empty.difference(&absent),
        Some(RunnerField::CredentialVolumes)
    );
}

fn frozen_kind_of(contract: RunnerContract) -> RunnerKind {
    match contract {
        RunnerContract::HostV1 => RunnerKind::Host,
        RunnerContract::ContainerV1 => RunnerKind::Container,
    }
}

#[test]
fn each_runner_contract_belongs_to_the_kind_the_packet_gives_it() {
    assert_eq!(RunnerContract::HostV1.kind(), RunnerKind::Host);
    assert_eq!(RunnerContract::ContainerV1.kind(), RunnerKind::Container);
    assert_ne!(
        RunnerContract::HostV1.kind(),
        RunnerContract::ContainerV1.kind()
    );
    for contract in [RunnerContract::HostV1, RunnerContract::ContainerV1] {
        assert_eq!(contract.kind(), frozen_kind_of(contract));
    }
}

fn image_grid() -> Vec<Option<ImageIdentity>> {
    let mut images = vec![None];
    for reference in ["ghcr.io/Example-Org/upstroke-Runner:v2.1", ""] {
        for id in ["sha256:1122", ""] {
            for digest in [None, Some("sha256:ffee".to_owned())] {
                images.push(Some(ImageIdentity {
                    reference: reference.to_owned(),
                    id: id.to_owned(),
                    digest,
                }));
            }
        }
    }
    images
}

#[test]
fn runner_completeness_is_decided_over_every_kind_and_field_combination() {
    let mut cells = 0_u32;
    let mut complete = 0_u32;
    for kind in [RunnerKind::Host, RunnerKind::Container] {
        for contract in [RunnerContract::HostV1, RunnerContract::ContainerV1] {
            for image in image_grid() {
                for creds in [None, Some(BTreeMap::new()), Some(volumes(&[("a", "v")]))] {
                    let policy = RunnerPolicy {
                        kind,
                        policy: contract,
                        image: image.clone(),
                        credential_volumes: creds.clone(),
                        mounts: Vec::new(),
                    };
                    let expected = if frozen_kind_of(contract) != kind {
                        Err(RunnerRecordDefect::ContractDoesNotMatchKind)
                    } else {
                        match kind {
                            RunnerKind::Host => {
                                if image.is_some() || creds.is_some() {
                                    Err(RunnerRecordDefect::HostWithContainerFields)
                                } else {
                                    Ok(())
                                }
                            }
                            RunnerKind::Container => match &image {
                                None => Err(RunnerRecordDefect::ContainerWithoutImage),
                                Some(image)
                                    if image.reference.is_empty() || image.id.is_empty() =>
                                {
                                    Err(RunnerRecordDefect::ImageNotIdentified)
                                }
                                Some(_) if creds.is_none() => {
                                    Err(RunnerRecordDefect::ContainerWithoutCredentialVolumes)
                                }
                                Some(_) => Ok(()),
                            },
                        }
                    };
                    assert_eq!(
                        policy.completeness(),
                        expected,
                        "kind {kind:?}, contract {contract:?}, image {image:?}, creds {creds:?}"
                    );
                    cells += 1;
                    if expected.is_ok() {
                        complete += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cells, 2 * 2 * 9 * 3, "the grid was not crossed in full");
    assert!(complete > 0 && complete < cells);
    assert_eq!(
        RunnerPolicy {
            kind: RunnerKind::Container,
            policy: RunnerContract::ContainerV1,
            image: Some(ImageIdentity {
                reference: "ghcr.io/Example-Org/upstroke-Runner:v2.1".to_owned(),
                id: "sha256:1122".to_owned(),
                digest: Some("sha256:ffee".to_owned()),
            }),
            credential_volumes: Some(volumes(&[("a", "v")])),
            mounts: Vec::new(),
        }
        .completeness(),
        Ok(()),
        "an ordinary complete container record with a reported digest was refused"
    );
}

#[test]
fn a_missing_digest_is_a_complete_record_but_not_an_equal_one() {
    let mut without = container_runner();
    if let Some(image) = without.image.as_mut() {
        image.digest = None;
    }
    assert_eq!(without.completeness(), Ok(()));
    assert_eq!(
        container_runner().difference(&without),
        Some(RunnerField::ImageDigest)
    );
}

#[test]
fn two_independently_built_identical_runners_are_the_same_runner() {
    let pairs: Vec<(&str, RunnerPolicy, RunnerPolicy)> = vec![
        ("a complete host runner", host_runner(), host_runner()),
        (
            "a container whose runtime reported no digest",
            no_digest_runner(),
            no_digest_runner(),
        ),
        (
            "a container needing no credentials",
            empty_credentials_runner(),
            empty_credentials_runner(),
        ),
        (
            "an ordinary container",
            container_runner(),
            container_runner(),
        ),
    ];
    for (name, mine, theirs) in pairs {
        assert_eq!(
            mine.completeness(),
            Ok(()),
            "{name} is not a complete record"
        );
        assert_eq!(mine, theirs, "{name} is not equal to itself");
        assert_eq!(mine.difference(&theirs), None, "{name} differs from itself");
        assert_eq!(
            theirs.difference(&mine),
            None,
            "{name} differs from itself the other way round"
        );
    }
}

#[test]
fn an_image_id_is_compared_byte_for_byte_in_both_directions() {
    let base_id = "sha256:11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";
    let movers: [(&str, String); 6] = [
        ("one interior byte", base_id.replacen("55", "45", 1)),
        ("ASCII case only", base_id.to_ascii_uppercase()),
        ("the first byte", format!("Sha256{}", &base_id[6..])),
        (
            "the last byte",
            format!("{}0", &base_id[..base_id.len() - 1]),
        ),
        ("a longer id with the same prefix", format!("{base_id}00")),
        (
            "a shorter id with the same prefix",
            base_id[..base_id.len() - 2].to_owned(),
        ),
    ];
    for (name, moved) in movers {
        assert_ne!(moved, base_id, "the {name} mover did not move anything");
        let mut other = container_runner();
        other
            .image
            .as_mut()
            .expect("a container image")
            .id
            .clone_from(&moved);
        assert_eq!(
            container_runner().difference(&other),
            Some(RunnerField::ImageId),
            "an id differing by {name} was accepted"
        );
        assert_eq!(
            other.difference(&container_runner()),
            Some(RunnerField::ImageId)
        );
    }
}

/// The members of a JSON object or list as this program writes it, each as its own text.
fn members(text: &str) -> Vec<String> {
    let inside = text
        .strip_prefix(['{', '['])
        .and_then(|rest| rest.strip_suffix(['}', ']']))
        .unwrap_or_default();
    let mut found = Vec::new();
    let mut member = String::new();
    let (mut depth, mut quoted, mut escaped) = (0_u32, false, false);
    for character in inside.chars() {
        match character {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '{' | '[' if !quoted => depth += 1,
            '}' | ']' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                found.push(std::mem::take(&mut member));
                continue;
            }
            _ => {}
        }
        member.push(character);
    }
    if !member.is_empty() {
        found.push(member);
    }
    found
}

fn key_and_value(member: &str) -> (&str, &str) {
    let (key, value) = member.split_once("\":").expect("a member of an object");
    (key.trim_start_matches('"'), value)
}

fn object_of(members: &[String]) -> String {
    format!("{{{}}}", members.join(","))
}

/// Every text that differs from `text` by one `change` at one place, with that place's path.
fn changed(text: &str, at: &str, change: fn(&str) -> Vec<String>) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = change(text)
        .into_iter()
        .map(|new| (at.to_owned(), new))
        .collect();
    let object = text.starts_with('{');
    if !object && !text.starts_with('[') {
        return found;
    }
    let all = members(text);
    for (index, member) in all.iter().enumerate() {
        let (lead, value, path) = if object {
            let (key, value) = key_and_value(member);
            let dot = if at.is_empty() { "" } else { "." };
            (format!("\"{key}\":"), value, format!("{at}{dot}{key}"))
        } else {
            (String::new(), member.as_str(), format!("{at}[{index}]"))
        };
        for (path, new) in changed(value, &path, change) {
            let mut all = all.clone();
            all.splice(index..=index, [format!("{lead}{new}")]);
            found.push((
                path,
                if object {
                    object_of(&all)
                } else {
                    format!("[{}]", all.join(","))
                },
            ));
        }
    }
    found
}

fn an_array_for_an_object(text: &str) -> Vec<String> {
    let all = members(text);
    if !text.starts_with('{') || all.is_empty() {
        return Vec::new();
    }
    let values: Vec<&str> = all.iter().map(|member| key_and_value(member).1).collect();
    vec![format!("[{}]", values.join(","))]
}

fn a_number_for_a_word(text: &str) -> Vec<String> {
    if !text.starts_with('"') {
        return Vec::new();
    }
    (0..TOPOLOGY_EVENT_KINDS.len())
        .map(|number| number.to_string())
        .collect()
}

fn an_object_for_a_word(text: &str) -> Vec<String> {
    if !text.starts_with('"') {
        return Vec::new();
    }
    vec![format!("{{{text}:null}}")]
}

fn a_key_left_out(text: &str) -> Vec<String> {
    if !text.starts_with('{') {
        return Vec::new();
    }
    let all = members(text);
    (0..all.len())
        .map(|index| {
            let mut all = all.clone();
            all.remove(index);
            object_of(&all)
        })
        .collect()
}

fn a_key_written_twice(text: &str) -> Vec<String> {
    if !text.starts_with('{') {
        return Vec::new();
    }
    let all = members(text);
    all.iter()
        .map(|member| object_of(&[all.as_slice(), std::slice::from_ref(member)].concat()))
        .collect()
}

fn a_key_added(text: &str) -> Vec<String> {
    if !text.starts_with('{') {
        return Vec::new();
    }
    let mut all = members(text);
    all.push(r#""added_by_hand":1"#.to_owned());
    vec![object_of(&all)]
}

fn from_a_log(text: &str) -> Result<TopologyEvent, FoldError> {
    TopologyFold::parse_log(format!("{text}\n").as_bytes())
        .map(|events| events.into_iter().next().expect("one line, one event"))
}

fn as_written(body: TopologyEventBody) -> String {
    serde_json::to_string(&TopologyEvent {
        ts: "2026-08-17T03:04:05.678Z".to_owned(),
        body,
    })
    .expect("serialize")
}

/// One change at every place of every line. The counts are the texts tried, those serde alone
/// reads, and those a log may hold; a new kind of event or a new field moves them.
#[test]
fn a_line_changed_at_one_place_is_refused_where_the_writer_would_not_write_that() {
    type Row = (fn(&str) -> Vec<String>, [usize; 3], &'static str);
    const FORM: &str = "`{}` is not in the form this program writes";
    let table: [Row; 6] = [
        (an_array_for_an_object, [286, 150, 0], FORM),
        (a_number_for_a_word, [20736, 80, 0], FORM),
        (an_object_for_a_word, [768, 162, 0], FORM),
        (
            a_key_written_twice,
            [1204, 394, 0],
            "a key is written twice in one object",
        ),
        (a_key_left_out, [1204, 132, 132], ""),
        (a_key_added, [286, 8, 8], ""),
    ];
    let mut lines: Vec<String> = every_kind().into_iter().map(as_written).collect();
    lines.extend(canonical_events().iter().map(ToString::to_string));
    for line in &lines {
        assert_eq!(
            from_a_log(line).expect("an unchanged line reads"),
            serde_json::from_str(line).expect("serde reads it"),
        );
    }
    let mut counted = Vec::new();
    for (change, _, why) in &table {
        let (mut tried, mut by_serde, mut by_the_log) = (0, 0, 0);
        for line in &lines {
            for (path, text) in changed(line, "", *change) {
                tried += 1;
                match (
                    serde_json::from_str::<TopologyEvent>(&text),
                    from_a_log(&text),
                ) {
                    (Ok(event), Ok(read)) => {
                        by_serde += 1;
                        by_the_log += 1;
                        assert_eq!(read, event, "{text}");
                    }
                    (Ok(_), Err(FoldError::RewrittenLog { line: 1, detail })) => {
                        by_serde += 1;
                        assert_eq!(detail, why.replace("{}", &path), "{text}");
                    }
                    (Err(_), Err(FoldError::RewrittenLog { line: 1, .. })) => {}
                    (alone, read) => panic!("serde {alone:?}, the log {read:?}: {text}"),
                }
            }
        }
        counted.push([tried, by_serde, by_the_log]);
    }
    assert_eq!(
        counted,
        table.map(|(_, counts, _)| counts),
        "tried, read by serde alone, read from a log"
    );
}

/// With its `raw_value` feature serde_json takes the text under this key for the value itself, so a
/// record could stand behind it in a form this program never writes.
#[test]
fn a_private_key_of_the_json_reader_is_refused() {
    const PRIVATE: &str = "$serde_json::private::RawValue";
    let line = |kind: &str| {
        canonical_events()
            .into_iter()
            .find(|event| event["event"] == kind)
            .expect("the kind")
    };
    let mut review = line("merge_verification_charged");
    review["data"]["reviews"][0] =
        serde_json::json!({PRIVATE: r#"["p","a","m",null,null,null,null,5,"unavailable"]"#});
    let mut column = line("capacity_snapshot");
    column["data"][PRIVATE] = "1".into();
    for text in [review.to_string(), column.to_string()] {
        assert!(
            matches!(
                from_a_log(&text),
                Err(FoldError::RewrittenLog { line: 1, .. })
            ),
            "{text}"
        );
    }
}

#[test]
fn a_line_that_says_the_same_in_another_spelling_is_read() {
    let spent = |spent_usd: f64| {
        as_written(TopologyEventBody::BudgetExceeded {
            data: BudgetExceeded4 {
                epoch: Epoch(2),
                budget: BudgetKind::Run,
                limit_usd: 5.0,
                spent_usd,
                key: None,
            },
        })
    };
    let limit = spent(5.25);
    assert_eq!(limit.matches("5.0").count(), 1, "{limit}");
    let defect = |citation: &str| {
        format!(
            concat!(
                r#"{{"ts":"2026-08-17T03:04:05.678Z","event":"design_defect","data":{{"#,
                r#""question":"q-1","context":"c","answer":"a","#,
                r#""attribution":"design_defect"{}}}}}"#,
            ),
            citation
        )
    };
    let snapshot = canonical_events()
        .into_iter()
        .find(|event| event["event"] == "capacity_snapshot")
        .expect("an informational kind")
        .to_string();
    let every_value = r#""data":{"zz":[null,false,-1,18446744073709551616,[[2],{"a":"b"}]],"#;
    let unknown = snapshot.replacen(r#""data":{"#, every_value, 1);
    assert_ne!(unknown, snapshot);
    let mut reads = vec![
        ("an unknown column with every kind of value", unknown),
        (
            "a dollar amount of 17 digits",
            spent(23.220_184_556_389_782),
        ),
        ("another one", spent(1.016_139_299_999_999_9)),
        ("one far below a cent", spent(5.924_227_831_275_747e-10)),
        ("a limit of 5.00", limit.replace("5.0", "5.00")),
        ("a limit of 5e0", limit.replace("5.0", "5e0")),
        ("spaces around the colons", limit.replace("\":", "\" : ")),
        ("a conviction without a citation", defect("")),
        (
            "a conviction with a blank one",
            defect(r#","citation":"  ""#),
        ),
        (
            "text that looks like keys",
            as_written(TopologyEventBody::DesignDefect {
                data: DesignDefect {
                    question: QuestionId::from("q-1"),
                    context: r#"":" \\":" {"a":1,"a":2} \"#.to_owned(),
                    answer: r#"\"#.to_owned(),
                    attribution: None,
                    citation: None,
                },
            }),
        ),
    ];
    for body in every_kind() {
        let line = as_written(body);
        let mut value: serde_json::Value = serde_json::from_str(&line).expect("json");
        if let Some(runner) = value.pointer_mut("/data/runner") {
            assert!(runner.get("mounts").is_none(), "{line}");
            runner["mounts"] = serde_json::json!([]);
            reads.push(("an empty list of mounts", value.to_string()));
        }
    }
    assert_eq!(reads.len(), 12, "both run records name a runner");
    for (name, text) in &reads {
        assert_eq!(
            from_a_log(text).unwrap_or_else(|refusal| panic!("{name}: {refusal:?}")),
            serde_json::from_str(text).expect("serde reads it"),
            "{name}"
        );
    }
    let whole = limit.replace("5.0", "5");
    serde_json::from_str::<TopologyEvent>(&whole).expect("serde alone reads a limit of 5");
    assert_eq!(
        from_a_log(&whole),
        Err(FoldError::RewrittenLog {
            line: 1,
            detail: "`data.limit_usd` is not in the form this program writes".to_owned(),
        })
    );
}
