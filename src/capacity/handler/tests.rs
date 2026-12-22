#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use crate::capacity::protocol::{
    Candidate, Candidates, MAX_LINE_BYTES, Profile, TokenCount, TokenUsage, UsdMicros,
    parse_answer, parse_close_answer,
};

#[cfg(test)]
mod close_sessions;
#[cfg(test)]
mod closes_and_bounds;
#[cfg(test)]
mod grants_and_protocol;
#[cfg(test)]
mod holds;
#[cfg(test)]
mod multi_candidate;
#[cfg(test)]
mod replay_and_apply;
#[cfg(test)]
mod sessions;

const T1: u64 = 1_796_706_000;
const T2: u64 = 1_796_706_600;
const T3: u64 = 1_796_707_200;

fn tok(text: &str) -> Token {
    Token::new(text).expect("a listed token")
}

fn ts(unix_seconds: u64) -> Time {
    Time::from_unix(unix_seconds).expect("a listed time")
}

fn listed(agent: &str, pool: &str, profile: Option<&str>) -> Listed {
    let profile = profile.map(|text| Profile::new(text).expect("a listed profile"));
    let binding = Binding {
        pool: Name::of(pool),
        profile,
    };
    Listed {
        agent: tok(agent),
        binding,
    }
}

fn request_with(
    work: &str,
    class: &str,
    agent: &str,
    model: &str,
    expected: Option<UsdMicros>,
    session: Option<Name>,
) -> Request {
    let candidates = Candidates::new(vec![Candidate {
        agent: tok(agent),
        model: Name::of(model),
    }])
    .expect("one candidate");
    Request::new(tok(work), tok(class), candidates, expected, session).expect("a listed request")
}

fn request(work: &str, agent: &str) -> Request {
    request_with(work, "build", agent, "claude-opus", None, None)
}

fn request_for_session(work: &str, agent: &str, session: Name) -> Request {
    request_with(work, "build", agent, "claude-opus", None, Some(session))
}

fn request_candidates(work: &str, pairs: &[(&str, &str)], session: Option<Name>) -> Request {
    let candidates = Candidates::new(
        pairs
            .iter()
            .map(|&(agent, model)| Candidate {
                agent: tok(agent),
                model: Name::of(model),
            })
            .collect(),
    )
    .expect("listed candidates");
    Request::new(tok(work), tok("build"), candidates, None, session).expect("a listed request")
}

fn request_line(work: &str, agent: &str) -> String {
    request(work, agent).render()
}

fn close_of(grant: &str, outcome: Outcome, cost: Option<UsdMicros>) -> Close {
    Close::new(tok(grant), outcome, cost, None, None).expect("a listed close")
}

fn close_full(
    grant: &str,
    outcome: Outcome,
    cost: Option<UsdMicros>,
    tokens: Option<TokenUsage>,
    session: Option<Name>,
) -> Close {
    Close::new(tok(grant), outcome, cost, tokens, session).expect("a listed close")
}

fn close_line(grant: &str, outcome: Outcome) -> String {
    close_of(grant, outcome, None).render()
}

fn decide_and_apply(ledger: &mut Ledger, line: &str, now: u64, pools: &[Listed]) -> String {
    let record = ledger.decide(line.as_bytes(), ts(now), pools);
    ledger.apply(&record).expect("a decision applies");
    record.line()
}

fn limited(resets_at: Option<u64>) -> Outcome {
    Outcome::Limited {
        resets_at: resets_at.map(ts),
    }
}

fn open_unbound(ledger: &mut Ledger, seq: u64, at: u64) {
    let asked = request(&format!("w-{seq:04}"), "claude");
    let grant = Grant {
        work: asked.work().clone(),
        grant: tok(&format!("g-{seq:04}")),
        agent: tok("claude"),
        binding: None,
        at: ts(at),
        as_of: None,
    };
    let record = Record::Asked {
        request: asked,
        answer: Answer::Grant(grant),
    };
    ledger.apply(&record).expect("an unbound grant applies");
}

fn close_held(ledger: &mut Ledger, seq: u64, at: u64) {
    let grant = tok(&format!("g-{seq:04}"));
    let answer = CloseAnswer::Closed(Closed {
        grant: grant.clone(),
        at: ts(at),
    });
    let close = Close::new(grant, Outcome::Held, None, None, None).expect("a held close");
    let record = Record::Closed { close, answer };
    ledger.apply(&record).expect("a held close applies");
}

fn step_and_replay(
    live: &mut Ledger,
    history: &mut Vec<Record>,
    line: &str,
    now: u64,
    pools: &[Listed],
) -> String {
    let replayed = Ledger::replay(history).expect("the history replays");
    assert_eq!(replayed, *live, "{line}");
    let record = live.decide(line.as_bytes(), ts(now), pools);
    let rebuilt = replayed.decide(line.as_bytes(), ts(now), pools);
    assert_eq!(rebuilt.line(), record.line(), "{line}");
    live.apply(&record).expect("a decision applies");
    history.push(record);
    rebuilt.line()
}

fn grant_of(work: &str, id: &str, agent: &str, binding: Option<Binding>, at: u64) -> Grant {
    Grant {
        work: tok(work),
        grant: tok(id),
        agent: tok(agent),
        binding,
        at: ts(at),
        as_of: None,
    }
}

fn grant_record(request: &Request, grant: Grant) -> Record {
    Record::Asked {
        request: request.clone(),
        answer: Answer::Grant(grant),
    }
}

fn closed_record(close: Close, grant: &str, at: u64) -> Record {
    let answer = CloseAnswer::Closed(Closed {
        grant: tok(grant),
        at: ts(at),
    });
    Record::Closed { close, answer }
}

fn assert_unfollowed(ledger: &mut Ledger, history: &[Record], record: &Record) {
    let before = ledger.clone();
    assert_eq!(ledger.apply(record), Err(Unfollowed), "{record:?}");
    assert_eq!(*ledger, before, "{record:?}");
    assert_eq!(Ledger::replay(history), Ok(before), "{record:?}");
    let mut written = history.to_vec();
    written.push(record.clone());
    assert_eq!(Ledger::replay(&written), Err(Unfollowed), "{record:?}");
}
