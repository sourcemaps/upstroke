use super::*;

pub(super) fn run_the_commit_corpus_shares_no_run_a_comparison_could_key_on() {
    let corpus = [
        ("candidate", SHA_CANDIDATE),
        ("head", SHA_HEAD),
        ("third", SHA_THIRD),
        ("base", SHA_BASE),
        ("tree", SHA_TREE),
        ("fourth", SHA_FOURTH),
        ("fifth", SHA_FIFTH),
    ];
    for (name, sha) in corpus {
        assert_eq!(sha.len(), 40, "{name} is not a full sha");
        assert!(
            sha.chars().all(|c| c.is_ascii_hexdigit()),
            "{name} is not hex"
        );
    }
    for (outer, (left_name, left)) in corpus.iter().enumerate() {
        for (inner, (right_name, right)) in corpus.iter().enumerate() {
            if outer >= inner {
                continue;
            }
            assert_ne!(left, right, "{left_name} and {right_name} are the same sha");
            for window in 0..=left.len() - 8 {
                let run = &left[window..window + 8];
                assert!(
                    !right.contains(run),
                    "{left_name} and {right_name} share the run `{run}`, so a comparison \
                     keyed on part of a sha could pass"
                );
            }
        }
    }
}

pub(super) fn run_merge_prepared_self_consistency_over_the_crossed_disposition_grid() {
    let dispositions = [
        PreparedDisposition::Fast,
        PreparedDisposition::StaleClean,
        PreparedDisposition::AlreadyPresent,
    ];
    let pins = [
        None,
        Some(GitRef::from(
            &format!("refs/upstroke/runs/{RUN_ID}/prepared/6")[..],
        )),
    ];
    let proposals = [
        CommitSha::from(SHA_CANDIDATE),
        CommitSha::from(SHA_HEAD),
        CommitSha::from(SHA_THIRD),
    ];
    let candidates = [
        CommitSha::from(SHA_CANDIDATE),
        CommitSha::from(SHA_FOURTH),
        CommitSha::from(SHA_FIFTH),
    ];
    let sources = [
        VerificationSource::CandidatePrepared {
            key: task_key(2),
            generation: GenerationId(4),
        },
        VerificationSource::Verification {
            sequence: SequenceId(6),
        },
    ];
    let records = [
        None,
        Some(verification(VerificationVerdict::Rejected)),
        Some(verification(VerificationVerdict::Passed)),
    ];

    let head = CommitSha::from(SHA_HEAD);
    let mut cells = 0_u32;
    for disposition in dispositions {
        for pin in &pins {
            for proposed in &proposals {
                for candidate_sha in &candidates {
                    for source in &sources {
                        for record in &records {
                            let event = MergePrepared {
                                sequence: SequenceId(6),
                                disposition,
                                expected_head: head.clone(),
                                proposed_sha: proposed.clone(),
                                key: task_key(2),
                                generation: GenerationId(4),
                                candidate_sha: candidate_sha.clone(),
                                candidate_ref: GitRef::from(
                                    &format!("refs/upstroke/runs/{RUN_ID}/candidates/2/4")[..],
                                ),
                                prepared_ref: pin.clone(),
                                verification_source: source.clone(),
                                verification: record.clone(),
                                satisfies: vec![task_key(2)],
                            };
                            let cited_candidate =
                                matches!(source, VerificationSource::CandidatePrepared { .. });
                            let expected = match disposition {
                                PreparedDisposition::Fast => {
                                    if pin.is_some() {
                                        Err(PreparedDefect::FastWithPreparedRef)
                                    } else if proposed != candidate_sha {
                                        Err(PreparedDefect::FastProposesAnotherCommit)
                                    } else if !cited_candidate {
                                        Err(PreparedDefect::FastWithoutCandidateSource)
                                    } else if record.is_some() {
                                        Err(PreparedDefect::FastWithVerification)
                                    } else {
                                        Ok(())
                                    }
                                }
                                PreparedDisposition::StaleClean => {
                                    if pin.is_none() {
                                        Err(PreparedDefect::StaleWithoutPreparedRef)
                                    } else if cited_candidate {
                                        Err(PreparedDefect::VerifiedWithoutVerificationSource)
                                    } else if record.is_none() {
                                        Err(PreparedDefect::VerifiedWithoutRecord)
                                    } else if !record
                                        .as_ref()
                                        .is_some_and(VerificationRecord::passed)
                                    {
                                        Err(PreparedDefect::VerificationDidNotPass)
                                    } else {
                                        Ok(())
                                    }
                                }
                                PreparedDisposition::AlreadyPresent => {
                                    if *proposed != head {
                                        Err(PreparedDefect::AlreadyPresentMovesTheHead)
                                    } else if cited_candidate {
                                        Err(PreparedDefect::VerifiedWithoutVerificationSource)
                                    } else if record.is_none() {
                                        Err(PreparedDefect::VerifiedWithoutRecord)
                                    } else if !record
                                        .as_ref()
                                        .is_some_and(VerificationRecord::passed)
                                    {
                                        Err(PreparedDefect::VerificationDidNotPass)
                                    } else {
                                        Ok(())
                                    }
                                }
                            };
                            assert_eq!(
                                event.self_consistency(),
                                expected,
                                "{disposition:?}, pin {}, proposed {proposed}, candidate \
                             {candidate_sha}, source {source:?}, record {:?}",
                                pin.is_some(),
                                record.as_ref().map(|r| r.verdict)
                            );
                            cells += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(
        cells,
        3 * 2 * 3 * 3 * 2 * 3,
        "the grid was not crossed in full"
    );
}

pub(super) fn run_a_fast_publication_publishes_the_commit_that_was_judged() {
    assert_eq!(merge_prepared_fast().self_consistency(), Ok(()));
    assert_eq!(
        merge_prepared_fast().proposed_sha,
        merge_prepared_fast().candidate_sha
    );
    assert!(merge_prepared_fast().prepared_ref.is_none());
    assert!(merge_prepared_fast().verification.is_none());

    let mut near = merge_prepared_fast();
    near.proposed_sha = CommitSha::from(SHA_CANDIDATE_ONE_BYTE_OFF);
    assert_ne!(near.proposed_sha.as_str(), SHA_CANDIDATE);
    assert_eq!(near.proposed_sha.as_str().len(), SHA_CANDIDATE.len());
    assert_eq!(
        near.self_consistency(),
        Err(PreparedDefect::FastProposesAnotherCommit)
    );
    let mut other = merge_prepared_fast();
    other.candidate_sha = CommitSha::from(SHA_CANDIDATE_ONE_BYTE_OFF);
    assert_eq!(
        other.self_consistency(),
        Err(PreparedDefect::FastProposesAnotherCommit)
    );
}

pub(super) fn run_a_fast_publication_carrying_a_verification_record_is_refused() {
    let mut carrying = merge_prepared_fast();
    assert!(carrying.verification.is_none());
    carrying.verification = Some(verification(VerificationVerdict::Passed));
    assert_eq!(
        carrying.self_consistency(),
        Err(PreparedDefect::FastWithVerification)
    );
}

pub(super) fn run_a_candidate_commit_is_parented_on_the_base_its_worktree_used() {
    let candidate = candidate_prepared();
    assert!(candidate.parent_is_base());
    assert_eq!(candidate.candidate().commit_sha, candidate.commit_sha);
    assert_eq!(candidate.candidate().key, candidate.key);

    let mut moved = candidate_prepared();
    moved.parent_sha = CommitSha::from(SHA_THIRD);
    assert!(!moved.parent_is_base());

    let mut rebased = candidate_prepared();
    rebased.base_sha = CommitSha::from(SHA_HEAD);
    assert!(!rebased.parent_is_base());

    let base = SHA_BASE;
    let near: [(&str, String); 4] = [
        ("one interior byte", base.replacen("2b1c", "2b1d", 1)),
        ("the same first character", format!("5{}", &SHA_THIRD[1..])),
        (
            "the same last character",
            format!("{}f", &SHA_THIRD[..SHA_THIRD.len() - 1]),
        ),
        (
            "the same first and last characters",
            format!("5{}f", &SHA_THIRD[1..SHA_THIRD.len() - 1]),
        ),
    ];
    for (name, parent) in near {
        assert_ne!(parent, base, "the {name} case did not move anything");
        assert_eq!(parent.len(), base.len(), "{name} changed the length");
        let mut candidate = candidate_prepared();
        candidate.parent_sha = CommitSha::from(&parent[..]);
        assert!(
            !candidate.parent_is_base(),
            "a parent differing by {name} was accepted as the base"
        );
        let mut other = candidate_prepared();
        other.base_sha = CommitSha::from(&parent[..]);
        assert!(!other.parent_is_base(), "{name}, moved on the base");
    }
}
