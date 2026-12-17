use super::types::{
    Candidates, Name, NameForm, Profile, Time, Token, TokenCount, TokenUsage, UsdMicros, VERSION,
};
use super::{Answer, Close, CloseAnswer, CloseDeny, Closed, Deny, Grant, Outcome, Request, Wait};

impl Request {
    /// Builds a `request`; returns `None` if `session` is `Some` and `candidates.len() != 1`
    /// (session resume requires a single candidate, design §27 cross-member rule 2).
    pub fn new(
        work: Token,
        class: Token,
        candidates: Candidates,
        expected: Option<UsdMicros>,
        session: Option<Name>,
    ) -> Option<Self> {
        if session.is_some() && candidates.len() != 1 {
            return None;
        }
        Some(Self {
            work,
            class,
            candidates,
            expected,
            session,
        })
    }

    /// Returns the work identifier token.
    pub fn work(&self) -> &Token {
        &self.work
    }

    /// Returns the work class token.
    pub fn class(&self) -> &Token {
        &self.class
    }

    /// Returns the ordered offered [`Candidates`].
    pub fn candidates(&self) -> &Candidates {
        &self.candidates
    }

    /// Returns the optional grant-local cost forecast hint.
    pub fn expected(&self) -> Option<UsdMicros> {
        self.expected
    }

    /// Returns the session name being resumed, or `None` for a new session.
    pub fn session(&self) -> Option<&Name> {
        self.session.as_ref()
    }

    pub fn render(&self) -> String {
        let mut line = Line::open("request");
        line.text("work", Some(self.work.as_str()));
        line.text("class", Some(self.class.as_str()));
        line.candidates(&self.candidates);
        line.number("expected_usd_micros", self.expected.map(UsdMicros::get));
        line.name("session", "session_sha256", self.session.as_ref());
        line.close()
    }
}

impl Answer {
    pub fn render(&self) -> String {
        match self {
            Self::Grant(grant) => grant.line(),
            Self::Wait(wait) => wait.line(),
            Self::Deny(deny) => deny.line(),
        }
    }
}

impl Close {
    /// Builds a `close`; returns `None` if `outcome` is [`Outcome::NotStarted`] and `session`
    /// is `Some` (design §27 cross-member rule 5).
    pub fn new(
        grant: Token,
        outcome: Outcome,
        cost: Option<UsdMicros>,
        tokens: Option<TokenUsage>,
        session: Option<Name>,
    ) -> Option<Self> {
        if outcome == Outcome::NotStarted && session.is_some() {
            return None;
        }
        Some(Self {
            grant,
            outcome,
            cost,
            tokens,
            session,
        })
    }

    /// Returns the grant id being closed.
    pub fn grant(&self) -> &Token {
        &self.grant
    }

    /// Returns the outcome reported for the grant.
    pub fn outcome(&self) -> Outcome {
        self.outcome
    }

    /// Returns the optional grant-local API-equivalent cost.
    pub fn cost(&self) -> Option<UsdMicros> {
        self.cost
    }

    /// Returns the optional grant-local [`TokenUsage`].
    pub fn tokens(&self) -> Option<TokenUsage> {
        self.tokens
    }

    /// Returns the optional resulting session reported by the close.
    pub fn session(&self) -> Option<&Name> {
        self.session.as_ref()
    }

    pub fn render(&self) -> String {
        let mut line = Line::open("close");
        line.text("grant", Some(self.grant.as_str()));
        line.text("outcome", Some(self.outcome.word()));
        line.number("cost_usd_micros", self.cost.map(UsdMicros::get));
        line.tokens("tokens", self.tokens);
        line.name("session", "session_sha256", self.session.as_ref());
        line.time("resets_at", self.outcome.resets_at());
        line.close()
    }
}

impl CloseAnswer {
    pub fn render(&self) -> String {
        match self {
            Self::Closed(closed) => closed.line(),
            Self::Deny(deny) => deny.line(),
        }
    }
}

impl Grant {
    fn line(&self) -> String {
        let (pool, profile) = match &self.binding {
            Some(binding) => (Some(&binding.pool), binding.profile.as_ref()),
            None => (None, None),
        };
        let mut line = Line::open("grant");
        line.text("work", Some(self.work.as_str()));
        line.text("grant", Some(self.grant.as_str()));
        line.text("agent", Some(self.agent.as_str()));
        line.name("pool", "pool_sha256", pool);
        line.text("profile", profile.map(Profile::as_str));
        line.time("at", Some(self.at));
        line.time("as_of", self.as_of);
        line.close()
    }
}

impl Wait {
    fn line(&self) -> String {
        let mut line = Line::open("wait");
        line.text("work", Some(self.work.as_str()));
        line.time("until", Some(self.until));
        line.text("reason", Some(self.reason.as_str()));
        line.time("at", Some(self.at));
        line.time("as_of", self.as_of);
        line.close()
    }
}

impl Deny {
    fn line(&self) -> String {
        deny_line(self.work.as_ref(), &self.reason, self.at, self.as_of)
    }
}

impl CloseDeny {
    fn line(&self) -> String {
        deny_line(None, &self.reason, self.at, self.as_of)
    }
}

fn deny_line(work: Option<&Token>, reason: &Token, at: Time, as_of: Option<Time>) -> String {
    let mut line = Line::open("deny");
    line.text("work", work.map(Token::as_str));
    line.text("reason", Some(reason.as_str()));
    line.time("at", Some(at));
    line.time("as_of", as_of);
    line.close()
}

impl Closed {
    fn line(&self) -> String {
        let mut line = Line::open("closed");
        line.text("grant", Some(self.grant.as_str()));
        line.time("at", Some(self.at));
        line.close()
    }
}

impl Outcome {
    fn word(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::NotHeld => "not-held",
            Self::Limited { .. } => "limited",
            Self::NotStarted => "not-started",
            Self::Unknown => "unknown",
        }
    }

    fn resets_at(self) -> Option<Time> {
        match self {
            Self::Limited { resets_at } => resets_at,
            Self::Held | Self::NotHeld | Self::NotStarted | Self::Unknown => None,
        }
    }
}

struct Line(String);

impl Line {
    fn open(kind: &str) -> Self {
        let mut line = Self(String::from("{"));
        line.number("protocol", Some(u64::from(VERSION)));
        line.text("type", Some(kind));
        line
    }

    fn member(&mut self, name: &str) {
        if self.0 != "{" {
            self.0.push(',');
        }
        push_string(&mut self.0, name);
        self.0.push(':');
    }

    fn text(&mut self, name: &str, value: Option<&str>) {
        self.member(name);
        match value {
            Some(text) => push_string(&mut self.0, text),
            None => self.0.push_str("null"),
        }
    }

    fn number(&mut self, name: &str, value: Option<u64>) {
        self.member(name);
        match value {
            Some(number) => self.0.push_str(&number.to_string()),
            None => self.0.push_str("null"),
        }
    }

    fn time(&mut self, name: &str, value: Option<Time>) {
        self.text(name, value.map(Time::text).as_deref());
    }

    fn name(&mut self, member: &str, digest_member: &str, value: Option<&Name>) {
        let (text, digest) = match value {
            Some(Name(NameForm::Text(text))) => (Some(text.as_str()), None),
            Some(Name(NameForm::Digest(digest))) => (None, Some(digest.as_str())),
            None => (None, None),
        };
        self.text(member, text);
        self.text(digest_member, digest);
    }

    fn candidates(&mut self, candidates: &Candidates) {
        self.member("candidates");
        self.0.push('[');
        for (index, candidate) in candidates.iter().enumerate() {
            if index > 0 {
                self.0.push(',');
            }
            let mut entry = ObjectBuf::open(&mut self.0);
            entry.text("agent", Some(candidate.agent.as_str()));
            entry.name("model", "model_sha256", Some(&candidate.model));
            entry.close();
        }
        self.0.push(']');
    }

    fn tokens(&mut self, name: &str, value: Option<TokenUsage>) {
        self.member(name);
        let Some(usage) = value else {
            self.0.push_str("null");
            return;
        };
        let mut obj = ObjectBuf::open(&mut self.0);
        obj.number("input", usage.input().map(TokenCount::get));
        obj.number("output", usage.output().map(TokenCount::get));
        obj.number(
            "cache_creation_input",
            usage.cache_creation_input().map(TokenCount::get),
        );
        obj.number(
            "cache_read_input",
            usage.cache_read_input().map(TokenCount::get),
        );
        obj.number(
            "reasoning_output",
            usage.reasoning_output().map(TokenCount::get),
        );
        obj.close();
    }

    fn close(mut self) -> String {
        self.0.push('}');
        self.0
    }
}

struct ObjectBuf<'a> {
    out: &'a mut String,
    has_members: bool,
}

impl<'a> ObjectBuf<'a> {
    fn open(out: &'a mut String) -> Self {
        out.push('{');
        Self {
            out,
            has_members: false,
        }
    }

    fn member(&mut self, name: &str) {
        if self.has_members {
            self.out.push(',');
        }
        self.has_members = true;
        push_string(self.out, name);
        self.out.push(':');
    }

    fn text(&mut self, name: &str, value: Option<&str>) {
        self.member(name);
        match value {
            Some(text) => push_string(self.out, text),
            None => self.out.push_str("null"),
        }
    }

    fn number(&mut self, name: &str, value: Option<u64>) {
        self.member(name);
        match value {
            Some(number) => self.out.push_str(&number.to_string()),
            None => self.out.push_str("null"),
        }
    }

    fn name(&mut self, member: &str, digest_member: &str, value: Option<&Name>) {
        let (text, digest) = match value {
            Some(Name(NameForm::Text(text))) => (Some(text.as_str()), None),
            Some(Name(NameForm::Digest(digest))) => (None, Some(digest.as_str())),
            None => (None, None),
        };
        self.text(member, text);
        self.text(digest_member, digest);
    }

    fn close(self) {
        self.out.push('}');
    }
}

fn push_string(line: &mut String, text: &str) {
    line.push('"');
    for character in text.chars() {
        match character {
            '"' => line.push_str("\\\""),
            '\\' => line.push_str("\\\\"),
            ' '..='~' => line.push(character),
            _ => {
                let mut units = [0; 2];
                for &unit in character.encode_utf16(&mut units).iter() {
                    line.push_str("\\u");
                    for shift in [12, 8, 4, 0] {
                        line.extend(char::from_digit((u32::from(unit) >> shift) & 0xf, 16));
                    }
                }
            }
        }
    }
    line.push('"');
}
