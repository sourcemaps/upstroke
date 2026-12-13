//! The tracker's way to a provider's usage endpoint: `curl`, as a subprocess,
//! through the Runner (DESIGN.md §4.2, §13).
//!
//! upstroke links no HTTP client. The engine never speaks HTTP, and the
//! tracker, which may, does it the way the engine does everything else that
//! reaches outside: it starts a separately installed tool and reads what the
//! tool prints. So the binary holds no TLS stack and no socket code, and the
//! tool's own proxy and certificate handling is the platform's.
//!
//! The standard's six questions for a subprocess integration
//! (CODING_STANDARDS.md §9), answered here:
//!
//! - **Discovery.** `curl` is resolved on `PATH` by the Runner, as every
//!   program is. An absent `curl` is [`TransportError::NotStarted`], carrying
//!   the Runner's own account of the lookup.
//! - **Directory and environment.** The directory is the Runner's for a
//!   probe, the process's current one. The environment is not the process's:
//!   the transport's own host Runner is built over the entries of one
//!   snapshot of it that `retained` keeps, which are `PATH`, the proxy,
//!   certificate and locale variables `curl` reads, so the operator's proxy
//!   settings apply, and on Windows the few a program there needs to start.
//!   Every other entry is dropped, and the Runner adds only what it reserves.
//!   `-q` is the first argument, so no `.curlrc` is read.
//! - **Timeout and cleanup.** `curl` is told to give up after
//!   [`TRANSFER_TIMEOUT`]; the Runner kills its process tree after
//!   [`PROCESS_TIMEOUT`] if it has not.
//! - **Exit status and output.** Both, since neither alone is sufficient:
//!   exit 0 with a body and a status line it printed, or an error. `curl` is
//!   not asked to fail on an HTTP error, so a 401 arrives as a status to
//!   classify rather than as exit 22 and nothing else.
//! - **Size and encoding.** The Runner bounds what it captures, `curl` is
//!   told the body's limit, and a body over [`MAX_BODY_BYTES`] is refused
//!   here whatever either did.
//! - **Secrets.** The credential is written to `curl`'s standard input as a
//!   config line and appears in no argument, no environment variable this
//!   module sets, and no error.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::{OsStr, OsString};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::runner::host::{HostEnvironment, HostRunner, KeyCase};
use crate::runner::{CommandSpec, Runner, RunnerRequest};

use super::provider::{UsageRequest, UsageResponse};

/// The program. A bare name: the Runner resolves it.
pub const CURL: &str = "curl";

/// How long `curl` may take to connect.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long `curl` may take over the whole transfer before it gives up.
pub const TRANSFER_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the Runner lets the process live. Longer than
/// [`TRANSFER_TIMEOUT`], so a healthy `curl` reports its own timeout and only
/// a wedged one is killed.
pub const PROCESS_TIMEOUT: Duration = Duration::from_secs(45);

/// The largest body a usage endpoint may answer with. A month of daily cost
/// buckets is a few kilobytes.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

/// The names of the environment entries `curl` is started with on every
/// platform: where programs are found, the proxy variables `curl` reads
/// (`http_proxy` in lower case alone), its certificate locations, and the
/// locale.
const RETAINED: &[&str] = &[
    "PATH",
    "http_proxy",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
    "no_proxy",
    "NO_PROXY",
    "CURL_CA_BUNDLE",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "LANG",
    "LC_ALL",
];

/// And where names compare without case, as on Windows: what a program there
/// needs to start and to find a temporary directory, and the extensions a
/// bare program name is resolved with.
const RETAINED_WITHOUT_CASE: &[&str] = &["SystemRoot", "windir", "TEMP", "TMP", "PATHEXT"];

/// Why a request produced no response.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    #[error("the request cannot be sent as written: {0}")]
    Unsendable(&'static str),
    #[error("`curl` could not be started ({0}); the tracker asks provider endpoints through it")]
    NotStarted(String),
    #[error("`curl` did not finish within {} seconds and was stopped", PROCESS_TIMEOUT.as_secs())]
    TimedOut,
    #[error("`curl` exited {code}: {stderr}")]
    Failed { code: String, stderr: String },
    #[error("the answer was larger than the {MAX_BODY_BYTES} bytes a usage report can be")]
    TooLarge,
    #[error("`curl` printed no status line after the body, so the answer cannot be classified")]
    NoStatus,
}

/// One HTTPS `GET`, answered or not. The seam the tracker is tested through:
/// production hands it [`CurlTransport`], a test hands it a table.
pub trait UsageTransport {
    /// # Errors
    ///
    /// [`TransportError`] when no HTTP response was obtained. A response with
    /// an error status is a response, and is returned as one.
    fn get(&self, request: &UsageRequest) -> Result<UsageResponse, TransportError>;
}

/// [`UsageTransport`] over a `curl` subprocess the Runner it owns starts.
/// Production builds it with [`CurlTransport::from_snapshot`] alone, over a
/// host Runner; only a test build can hand it another Runner.
pub struct CurlTransport<R = HostRunner> {
    runner: R,
    asked: AtomicU32,
}

impl CurlTransport {
    /// The transport over a host Runner of its own, whose environment is the
    /// entries of `snapshot`, the process's environment, that `retained`
    /// keeps under this platform's rule for names.
    #[must_use]
    pub fn from_snapshot(snapshot: Vec<(OsString, OsString)>) -> Self {
        let case = KeyCase::current();
        let environment = HostEnvironment::with_base(retained(snapshot, case), case);
        Self {
            runner: HostRunner::new().with_environment(environment),
            asked: AtomicU32::new(0),
        }
    }
}

/// The entries of `snapshot` `curl` is started with: each whose name is one of
/// [`RETAINED`], or under [`KeyCase::Insensitive`] one of
/// [`RETAINED_WITHOUT_CASE`] too, compared as the host Runner compares names.
/// They are kept in their order and as they are, so a name keeps its
/// spelling, a repeated name every entry it has, and a value, empty or not
/// text, its native code units. Every other entry is dropped, a
/// `GIT_NO_REPLACE_OBJECTS` among them: the Runner sets its own.
fn retained(snapshot: Vec<(OsString, OsString)>, case: KeyCase) -> Vec<(OsString, OsString)> {
    let without_case: &[&str] = match case {
        KeyCase::Sensitive => &[],
        KeyCase::Insensitive => RETAINED_WITHOUT_CASE,
    };
    snapshot
        .into_iter()
        .filter(|(name, _)| {
            RETAINED
                .iter()
                .chain(without_case)
                .any(|kept| case.same_key(name, OsStr::new(kept)))
        })
        .collect()
}

/// The arguments every request is made with. No address and no header: those
/// go on standard input, where a process listing cannot read them.
#[must_use]
pub fn arguments() -> Vec<String> {
    [
        "-q",
        "--silent",
        "--show-error",
        "--proto",
        "=https",
        "--tlsv1.2",
        "--connect-timeout",
        &CONNECT_TIMEOUT.as_secs().to_string(),
        "--max-time",
        &TRANSFER_TIMEOUT.as_secs().to_string(),
        "--max-filesize",
        &MAX_BODY_BYTES.to_string(),
        "--write-out",
        "\\n%{http_code}",
        "--config",
        "-",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// The request as `curl` config lines: the address, then one `header` line
/// per header, the credential's last.
///
/// # Errors
///
/// [`TransportError::Unsendable`] for a value `curl`'s config syntax cannot
/// carry on one line. A config file is one option per line, so a newline in a
/// value would end the line and begin an option of the value's choosing; a
/// control character anywhere is refused rather than escaped, and nothing
/// about the refused value is repeated, because it may be the credential.
pub fn config(request: &UsageRequest) -> Result<String, TransportError> {
    if !request.url.starts_with("https://") {
        return Err(TransportError::Unsendable(
            "the address is not an https:// address",
        ));
    }
    let secret = request.credential.secret.expose();
    if secret.is_empty() {
        return Err(TransportError::Unsendable("the credential is empty"));
    }
    let mut lines = vec![format!("url = {}", quoted(&request.url, "the address")?)];
    for (name, value) in &request.headers {
        lines.push(header_line(name, value, "a header")?);
    }
    lines.push(header_line(
        request.credential.header,
        &format!("{}{secret}", request.credential.scheme),
        "the credential",
    )?);
    let mut text = lines.join("\n");
    text.push('\n');
    Ok(text)
}

fn header_line(name: &str, value: &str, what: &'static str) -> Result<String, TransportError> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(TransportError::Unsendable("a header name is not a token"));
    }
    Ok(format!(
        "header = {}",
        quoted(&format!("{name}: {value}"), what)?
    ))
}

/// `text` as a double-quoted `curl` config value: `\` and `"` escaped, and
/// anything a line cannot hold refused.
fn quoted(text: &str, what: &'static str) -> Result<String, TransportError> {
    if text.chars().any(char::is_control) {
        return Err(TransportError::Unsendable(match what {
            "the credential" => {
                "the credential holds a control character, such as a line break; a key is one \
                 line of printable text"
            }
            "the address" => "the address holds a control character",
            _ => "a header holds a control character",
        }));
    }
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        if matches!(character, '\\' | '"') {
            out.push('\\');
        }
        out.push(character);
    }
    out.push('"');
    Ok(out)
}

/// What `curl` printed, as a response: everything before the last line is the
/// body, and the last line is the status `--write-out` appended.
///
/// # Errors
///
/// [`TransportError::NoStatus`] when the last line is not a three-digit
/// status, and [`TransportError::TooLarge`] for a body over the bound.
pub fn response(stdout: &str) -> Result<UsageResponse, TransportError> {
    let (body, status) = stdout.rsplit_once('\n').ok_or(TransportError::NoStatus)?;
    if status.len() != 3 || !status.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(TransportError::NoStatus);
    }
    let status: u16 = status.parse().map_err(|_| TransportError::NoStatus)?;
    if body.len() > MAX_BODY_BYTES {
        return Err(TransportError::TooLarge);
    }
    Ok(UsageResponse {
        status,
        body: body.to_owned(),
    })
}

/// Text `curl` or the Runner produced, made fit for one terminal line.
fn one_line(text: &str, max: usize) -> String {
    let mut out: String = text
        .trim()
        .chars()
        .take(max)
        .map(|c| {
            if c == ' ' || c.is_ascii_graphic() {
                c
            } else {
                ' '
            }
        })
        .collect();
    if text.trim().chars().nth(max).is_some() {
        out.push('…');
    }
    out
}

impl<R> CurlTransport<R> {
    /// The request [`UsageTransport::get`] hands the Runner, and the only
    /// place one is built: `curl` as an agent's probe, the next ordinal, the
    /// arguments, and the config on standard input.
    fn runner_request(&self, request: &UsageRequest) -> Result<RunnerRequest, TransportError> {
        let stdin = config(request)?;
        let mut command = CommandSpec::new(CURL);
        for argument in arguments() {
            command = command.arg(argument);
        }
        let ordinal = self.asked.fetch_add(1, Ordering::Relaxed);
        crate::agent::probe_request(CURL, command.stdin(stdin), ordinal, PROCESS_TIMEOUT)
            .map_err(|error| TransportError::NotStarted(one_line(&error.to_string(), 300)))
    }
}

impl<R: Runner> UsageTransport for CurlTransport<R> {
    fn get(&self, request: &UsageRequest) -> Result<UsageResponse, TransportError> {
        let request = self.runner_request(request)?;
        let output = self
            .runner
            .run_blocking(&request)
            .map_err(|error| TransportError::NotStarted(one_line(&error.to_string(), 300)))?;
        if output.timed_out {
            return Err(TransportError::TimedOut);
        }
        if output.output_limited {
            return Err(TransportError::TooLarge);
        }
        if output.code != Some(0) {
            return Err(TransportError::Failed {
                code: output
                    .code
                    .map_or_else(|| "by a signal".to_owned(), |code| code.to_string()),
                stderr: one_line(&output.stderr, 300),
            });
        }
        response(&output.stdout)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::super::provider::{Credential, Secret};
    use super::*;
    use crate::agent::ProcessOutput;
    use crate::runner::{RunFuture, RunnerCall, RunnerError, RunnerRequest};

    /// A transport over a Runner the test hands it, which only a test build
    /// can make: production has `from_snapshot` alone.
    impl<R: Runner> CurlTransport<R> {
        fn with_runner(runner: R) -> Self {
            Self {
                runner,
                asked: AtomicU32::new(0),
            }
        }
    }

    fn request(secret: &str) -> UsageRequest {
        UsageRequest {
            url: "https://api.example.test/v1/usage?starting_at=2026-11-01T00:00:00Z&limit=31"
                .to_owned(),
            headers: vec![("anthropic-version", "2026-10-21".to_owned())],
            credential: Credential {
                header: "x-api-key",
                scheme: "",
                secret: Secret::new(secret.to_owned()),
            },
        }
    }

    /// A Runner that records what it was asked to run and answers from a
    /// table, so the transport is driven with no process and no network.
    struct Scripted {
        answer: Result<ProcessOutput, String>,
        seen: Mutex<Vec<RunnerRequest>>,
    }

    impl Scripted {
        fn answering(code: Option<i32>, stdout: &str, stderr: &str) -> Self {
            Self {
                answer: Ok(ProcessOutput {
                    code,
                    stdout: stdout.to_owned(),
                    stderr: stderr.to_owned(),
                    duration: Duration::ZERO,
                    timed_out: false,
                    output_limited: false,
                }),
                seen: Mutex::new(Vec::new()),
            }
        }

        fn seen(&self) -> Vec<RunnerRequest> {
            self.seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }
    }

    impl Runner for Scripted {
        fn run<'a>(&'a self, request: &'a RunnerRequest, _call: RunnerCall<'a>) -> RunFuture<'a> {
            self.seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(request.clone());
            let answer = match &self.answer {
                Ok(output) => Ok(output.clone()),
                Err(message) => Err(RunnerError::never_started(
                    &request.invocation,
                    crate::error::UpstrokeError::Refused {
                        message: message.clone(),
                    },
                )),
            };
            Box::pin(async move { answer })
        }
    }

    #[test]
    fn the_request_goes_to_curl_on_standard_input_and_the_secret_is_in_no_argument() {
        let runner = Scripted::answering(Some(0), "{\"data\":[]}\n200", "");
        let transport = CurlTransport::with_runner(runner);
        let answer = transport
            .get(&request("sk-admin-s3cr3t"))
            .expect("curl answered");
        assert_eq!(
            answer,
            UsageResponse {
                status: 200,
                body: "{\"data\":[]}".to_owned(),
            }
        );

        let seen = transport.runner.seen();
        assert_eq!(seen.len(), 1);
        let ran = &seen[0];
        assert_eq!(ran.command.program, "curl");
        assert_eq!(ran.command.args, arguments());
        assert_eq!(ran.timeout, PROCESS_TIMEOUT);
        assert!(
            ran.command.env.is_empty(),
            "nothing is added to the environment"
        );
        assert!(
            ran.credential_profile.is_none(),
            "curl is started with no credential profile"
        );
        for argument in &ran.command.args {
            assert!(!argument.contains("s3cr3t"), "{argument}");
            assert!(!argument.contains("example.test"), "{argument}");
        }
        assert_eq!(
            std::str::from_utf8(&ran.command.stdin).expect("the config is text"),
            "url = \"https://api.example.test/v1/usage?starting_at=2026-11-01T00:00:00Z&limit=31\"\n\
             header = \"anthropic-version: 2026-10-21\"\n\
             header = \"x-api-key: sk-admin-s3cr3t\"\n"
        );
    }

    #[test]
    fn command_payload_debug_hides_recorded_curl_input() {
        let workspace = crate::agent::probe_workspace();
        let shown = format!("{workspace:?}");
        let shown_packed: String = shown.split_whitespace().collect();
        let short_secret = "synth-curl-secret-zq4w";
        let short_decimal = short_secret
            .bytes()
            .map(|byte| byte.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let secret = if shown.contains(short_secret) || shown_packed.contains(&short_decimal) {
            format!("synth-curl-secret-{}", "q".repeat(shown.len()))
        } else {
            short_secret.to_owned()
        };
        let decimal = secret
            .bytes()
            .map(|byte| byte.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let asked = request(&secret);
        let runner = Scripted::answering(Some(0), "{\"data\":[]}\n200", "");
        let transport = CurlTransport::with_runner(runner);
        assert!(
            transport.get(&asked).is_ok(),
            "the transport call returns no error"
        );
        let seen = transport.runner.seen();
        let ran = seen.first().expect("no request was recorded");
        let stdin = String::from_utf8_lossy(&ran.command.stdin);
        assert!(
            stdin.contains(&secret),
            "the recorded stdin contains the supplied secret"
        );
        let command = &ran.command;
        let quoted_arguments: Vec<String> = command
            .args
            .iter()
            .map(|argument| format!("{argument:?}"))
            .collect();
        let expected_compact = [
            format!("CommandSpec {{ program: {:?}", command.program),
            format!("args: [{}]", quoted_arguments.join(", ")),
            format!("env_entries: {}", command.env.len()),
            format!("stdin_bytes: {}", command.stdin.len()),
            format!("settings_file: {:?} }}", command.settings_file),
        ]
        .join(", ");
        let pretty_arguments: Vec<String> = quoted_arguments
            .iter()
            .map(|argument| format!("        {argument},"))
            .collect();
        let pretty_settings = format!("{:#?}", command.settings_file).replace('\n', "\n    ");
        let expected_pretty = [
            "CommandSpec {".to_owned(),
            format!("    program: {:?},", command.program),
            "    args: [".to_owned(),
        ]
        .into_iter()
        .chain(pretty_arguments)
        .chain([
            "    ],".to_owned(),
            format!("    env_entries: {},", command.env.len()),
            format!("    stdin_bytes: {},", command.stdin.len()),
            format!("    settings_file: {pretty_settings},"),
            "}".to_owned(),
        ])
        .collect::<Vec<_>>()
        .join("\n");
        assert!(
            format!("{command:?}") == expected_compact,
            "the compact layout of the recorded command equals its expected structure"
        );
        assert!(
            format!("{command:#?}") == expected_pretty,
            "the pretty layout of the recorded command equals its expected structure"
        );
        let compact_workspace = format!("workspace: {:?}", ran.workspace);
        let pretty_workspace = format!("\n    workspace: {:#?},\n", ran.workspace);
        for (layout, workspace_field) in [
            (format!("{ran:?}"), compact_workspace),
            (format!("{ran:#?}"), pretty_workspace),
        ] {
            assert!(
                !layout.contains(&asked.url),
                "the request address is absent from the layout"
            );
            let (before, after) = layout
                .split_once(&workspace_field)
                .expect("the layout shows the recorded workspace field");
            for outside in [before, after] {
                assert!(
                    !outside.contains(&secret),
                    "the secret text is absent from the layout outside the workspace field"
                );
                let packed: String = outside.split_whitespace().collect();
                assert!(
                    !packed.contains(&decimal),
                    "the packed decimal secret bytes are absent outside the workspace field"
                );
            }
        }
    }

    #[test]
    fn the_arguments_disable_curlrc_first_and_allow_nothing_but_https() {
        let arguments = arguments();
        assert_eq!(arguments.first().map(String::as_str), Some("-q"));
        let follows = |flag: &str| {
            arguments
                .iter()
                .position(|argument| argument == flag)
                .and_then(|at| arguments.get(at + 1))
                .map(String::as_str)
        };
        assert_eq!(follows("--proto"), Some("=https"));
        assert_eq!(follows("--config"), Some("-"));
        assert_eq!(follows("--write-out"), Some("\\n%{http_code}"));
        assert_eq!(follows("--max-time"), Some("30"));
        assert_eq!(follows("--connect-timeout"), Some("10"));
        assert_eq!(follows("--max-filesize"), Some("1048576"));
        for forbidden in [
            "-L",
            "--location",
            "--location-trusted",
            "-k",
            "--insecure",
            "-H",
        ] {
            assert!(
                !arguments.iter().any(|argument| argument == forbidden),
                "`{forbidden}` follows redirects, drops verification or puts a header on the \
                 command line"
            );
        }
        assert!(TRANSFER_TIMEOUT < PROCESS_TIMEOUT);
    }

    #[test]
    fn a_quote_or_a_backslash_in_a_value_is_escaped_and_cannot_end_the_value() {
        let config = config(&request(r#"a"b\c"#)).expect("printable text is sendable");
        assert!(
            config.ends_with("header = \"x-api-key: a\\\"b\\\\c\"\n"),
            "{config}"
        );
        assert_eq!(config.lines().count(), 3, "{config}");
    }

    #[test]
    fn a_value_that_could_start_a_second_config_line_is_refused_and_not_repeated() {
        for hostile in [
            "zq9s3cr3t\noutput = /tmp/x",
            "zq9s3cr3t\r\nurl = \"https://elsewhere.test\"",
            "zq9s3cr3t\u{0}",
            "zq9s3cr3t\tvalue",
            "zq9s3cr3t\u{1b}[2J",
        ] {
            let error = config(&request(hostile)).expect_err("one option per line");
            assert!(matches!(error, TransportError::Unsendable(_)), "{error:?}");
            let said = error.to_string();
            assert!(!said.contains("zq9s3cr3t"), "{said}");
            assert!(said.chars().all(|c| !c.is_control()), "{said:?}");
        }
        assert_eq!(
            config(&request("")),
            Err(TransportError::Unsendable("the credential is empty"))
        );

        let mut plain_http = request("key");
        plain_http.url = "http://api.example.test/v1/usage".to_owned();
        assert!(matches!(
            config(&plain_http),
            Err(TransportError::Unsendable(_))
        ));

        let mut split_header = request("key");
        split_header.headers = vec![("accept", "a\nheader = \"x: y\"".to_owned())];
        assert!(matches!(
            config(&split_header),
            Err(TransportError::Unsendable(_))
        ));

        let mut odd_name = request("key");
        odd_name.headers = vec![("x y", "v".to_owned())];
        assert!(matches!(
            config(&odd_name),
            Err(TransportError::Unsendable(_))
        ));
    }

    #[test]
    fn a_refused_request_starts_no_process() {
        let runner = Scripted::answering(Some(0), "\n200", "");
        let transport = CurlTransport::with_runner(runner);
        assert!(transport.get(&request("key\nurl = x")).is_err());
        assert!(transport.runner.seen().is_empty());
    }

    #[test]
    fn the_status_is_the_last_line_and_the_body_is_everything_before_it() {
        assert_eq!(
            response("{\"a\":1}\n200"),
            Ok(UsageResponse {
                status: 200,
                body: "{\"a\":1}".to_owned(),
            })
        );
        assert_eq!(
            response("line one\nline two\n\n401"),
            Ok(UsageResponse {
                status: 401,
                body: "line one\nline two\n".to_owned(),
            })
        );
        assert_eq!(
            response("\n000"),
            Ok(UsageResponse {
                status: 0,
                body: String::new(),
            }),
            "curl prints 000 when it got no response; the status is classified, not trusted"
        );
        for unreadable in [
            "",
            "200",
            "{\"a\":1}",
            "body\n20",
            "body\n2000",
            "body\n2x0",
            "body\n",
        ] {
            assert_eq!(
                response(unreadable),
                Err(TransportError::NoStatus),
                "{unreadable:?}"
            );
        }
        let large = format!("{}\n200", "x".repeat(MAX_BODY_BYTES + 1));
        assert_eq!(response(&large), Err(TransportError::TooLarge));
    }

    #[test]
    fn a_curl_that_fails_times_out_or_cannot_start_is_an_error_that_says_which() {
        let failed = Scripted::answering(
            Some(6),
            "\n000",
            "curl: (6) Could not resolve host: api.example.test\n",
        );
        assert_eq!(
            CurlTransport::with_runner(failed).get(&request("key")),
            Err(TransportError::Failed {
                code: "6".to_owned(),
                stderr: "curl: (6) Could not resolve host: api.example.test".to_owned(),
            })
        );

        let killed = Scripted::answering(None, "", "");
        assert!(matches!(
            CurlTransport::with_runner(killed).get(&request("key")),
            Err(TransportError::Failed { code, .. }) if code == "by a signal"
        ));

        let mut wedged = Scripted::answering(None, "", "");
        if let Ok(output) = &mut wedged.answer {
            output.timed_out = true;
        }
        assert_eq!(
            CurlTransport::with_runner(wedged).get(&request("key")),
            Err(TransportError::TimedOut)
        );

        let mut flooding = Scripted::answering(None, "", "");
        if let Ok(output) = &mut flooding.answer {
            output.output_limited = true;
        }
        assert_eq!(
            CurlTransport::with_runner(flooding).get(&request("key")),
            Err(TransportError::TooLarge)
        );

        let absent = Scripted {
            answer: Err("`curl` was not found on PATH".to_owned()),
            seen: Mutex::new(Vec::new()),
        };
        let error = CurlTransport::with_runner(absent)
            .get(&request("key"))
            .expect_err("no curl, no answer");
        assert!(matches!(error, TransportError::NotStarted(_)), "{error:?}");
        assert!(error.to_string().contains("not found on PATH"), "{error}");
    }

    #[test]
    fn each_request_is_its_own_invocation() {
        let runner = Scripted::answering(Some(0), "\n200", "");
        let transport = CurlTransport::with_runner(runner);
        for _ in 0..3 {
            transport.get(&request("key")).expect("curl answered");
        }
        let ids: Vec<String> = transport
            .runner
            .seen()
            .iter()
            .map(|request| request.invocation.render())
            .collect();
        assert_eq!(
            ids,
            vec!["p.agent-curl.o0", "p.agent-curl.o1", "p.agent-curl.o2"]
        );
    }

    #[test]
    fn what_curl_wrote_to_stderr_is_one_bounded_printable_line() {
        assert_eq!(one_line("  a\nb\u{1b}[2Jc  ", 300), "a b [2Jc");
        assert_eq!(one_line(&"x".repeat(400), 300).chars().count(), 301);
    }

    #[test]
    fn billing_curl_filters_the_snapshot_by_platform() {
        let text = |name: &str, value: &str| (OsString::from(name), OsString::from(value));
        #[cfg(unix)]
        let nontext = || {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(b"/qxz/tls/certs-\xff\xfe".to_vec())
        };
        #[cfg(windows)]
        let nontext = || {
            use std::os::windows::ffi::OsStringExt;
            OsString::from_wide(&[0x2f, 0x71, 0xd800, 0x78])
        };
        let snapshot = |omitted: &[&str]| -> Vec<(OsString, OsString)> {
            [
                text("QXZ_ORDINARY_NAME", "qxz-ordinary-value"),
                text("PATH", "/qxz/bin:/qxz/usr/bin"),
                text("http_proxy", "http://one.proxy.qxz.invalid:3128"),
                text("HOME", "/qxz/home"),
                text("HTTP_PROXY", "http://two.proxy.qxz.invalid:3128"),
                text("https_proxy", "http://three.proxy.qxz.invalid:3128"),
                text("USERPROFILE", r"C:\Users\qxz"),
                text("HTTPS_PROXY", "http://four.proxy.qxz.invalid:3128"),
                text("QXZ_SYNTHETIC_API_KEY", "qxz-synthetic-secret"),
                text("all_proxy", "socks5://five.proxy.qxz.invalid:1080"),
                text("ALL_PROXY", "socks5://six.proxy.qxz.invalid:1080"),
                text("SSLKEYLOGFILE", "/qxz/tls/keys.log"),
                text("no_proxy", ""),
                text("NO_PROXY", "localhost,.qxz.invalid"),
                text("GIT_CONFIG_PARAMETERS", "'qxz.key'='qxz-value'"),
                text("CURL_CA_BUNDLE", "/qxz/tls/bundle.pem"),
                text("GIT_WORK_TREE", "/qxz/tree"),
                text("SSL_CERT_FILE", "/qxz/tls/cert.pem"),
                (OsString::from("SSL_CERT_DIR"), nontext()),
                text("GIT_NO_REPLACE_OBJECTS", "0"),
                text("LANG", "qx_QZ.UTF-8"),
                text("LC_ALL", "qx_QZ"),
                text("SystemRoot", r"C:\QxzWindows"),
                text("windir", r"C:\QxzWindows"),
                text("TEMP", r"C:\QxzTemp"),
                text("TMP", r"C:\QxzTmp"),
                text("PATHEXT", ".QXZ;.EXE"),
                text("Path", r"C:\qxz\bin"),
                text("LANG", "qz_QX.UTF-8"),
            ]
            .into_iter()
            .filter(|(name, _)| {
                !omitted
                    .iter()
                    .any(|left_out| name.as_os_str() == OsStr::new(left_out))
            })
            .collect()
        };
        let omitted = ["https_proxy", "HTTPS_PROXY", "CURL_CA_BUNDLE", "windir"];
        let has_pathext = |kept: &[(OsString, OsString)]| {
            kept.iter()
                .any(|(name, _)| name.as_os_str() == OsStr::new("PATHEXT"))
        };
        // How many names `full` keeps an entry of and `rest` keeps none of, comparing names as
        // `case` does: a name counts once, however many entries or spellings it has.
        let lost = |case: KeyCase, full: &[(OsString, OsString)], rest: &[(OsString, OsString)]| {
            let mut names: Vec<&OsString> = Vec::new();
            for (name, _) in full {
                if !rest.iter().any(|(kept, _)| case.same_key(kept, name))
                    && !names.iter().any(|counted| case.same_key(counted, name))
                {
                    names.push(name);
                }
            }
            names.len()
        };

        let with_case_full = vec![
            text("PATH", "/qxz/bin:/qxz/usr/bin"),
            text("http_proxy", "http://one.proxy.qxz.invalid:3128"),
            text("https_proxy", "http://three.proxy.qxz.invalid:3128"),
            text("HTTPS_PROXY", "http://four.proxy.qxz.invalid:3128"),
            text("all_proxy", "socks5://five.proxy.qxz.invalid:1080"),
            text("ALL_PROXY", "socks5://six.proxy.qxz.invalid:1080"),
            text("no_proxy", ""),
            text("NO_PROXY", "localhost,.qxz.invalid"),
            text("CURL_CA_BUNDLE", "/qxz/tls/bundle.pem"),
            text("SSL_CERT_FILE", "/qxz/tls/cert.pem"),
            (OsString::from("SSL_CERT_DIR"), nontext()),
            text("LANG", "qx_QZ.UTF-8"),
            text("LC_ALL", "qx_QZ"),
            text("LANG", "qz_QX.UTF-8"),
        ];
        let kept = retained(snapshot(&[]), KeyCase::Sensitive);
        assert!(
            kept == with_case_full,
            "where names compare with case, the full snapshot keeps other than exactly the \
             entries of the thirteen names as spelled, in order, both LANG entries and each value \
             as given"
        );
        assert!(
            !has_pathext(&kept),
            "where names compare with case, PATHEXT is kept"
        );

        let with_case_partial = vec![
            text("PATH", "/qxz/bin:/qxz/usr/bin"),
            text("http_proxy", "http://one.proxy.qxz.invalid:3128"),
            text("all_proxy", "socks5://five.proxy.qxz.invalid:1080"),
            text("ALL_PROXY", "socks5://six.proxy.qxz.invalid:1080"),
            text("no_proxy", ""),
            text("NO_PROXY", "localhost,.qxz.invalid"),
            text("SSL_CERT_FILE", "/qxz/tls/cert.pem"),
            (OsString::from("SSL_CERT_DIR"), nontext()),
            text("LANG", "qx_QZ.UTF-8"),
            text("LC_ALL", "qx_QZ"),
            text("LANG", "qz_QX.UTF-8"),
        ];
        let kept_partial = retained(snapshot(&omitted), KeyCase::Sensitive);
        assert!(
            kept_partial == with_case_partial,
            "where names compare with case, a snapshot without three of the names keeps other \
             than exactly the entries of the rest, in order and as given"
        );
        assert!(
            !kept_partial.is_empty() && lost(KeyCase::Sensitive, &kept, &kept_partial) == 3,
            "where names compare with case, the partial snapshot keeps no entry or lacks other \
             than exactly three of the names the full one keeps, a name counted once however \
             many entries it has"
        );
        assert!(
            retained(Vec::new(), KeyCase::Sensitive).is_empty(),
            "where names compare with case, an empty snapshot keeps an entry"
        );

        let without_case_full = vec![
            text("PATH", "/qxz/bin:/qxz/usr/bin"),
            text("http_proxy", "http://one.proxy.qxz.invalid:3128"),
            text("HTTP_PROXY", "http://two.proxy.qxz.invalid:3128"),
            text("https_proxy", "http://three.proxy.qxz.invalid:3128"),
            text("HTTPS_PROXY", "http://four.proxy.qxz.invalid:3128"),
            text("all_proxy", "socks5://five.proxy.qxz.invalid:1080"),
            text("ALL_PROXY", "socks5://six.proxy.qxz.invalid:1080"),
            text("no_proxy", ""),
            text("NO_PROXY", "localhost,.qxz.invalid"),
            text("CURL_CA_BUNDLE", "/qxz/tls/bundle.pem"),
            text("SSL_CERT_FILE", "/qxz/tls/cert.pem"),
            (OsString::from("SSL_CERT_DIR"), nontext()),
            text("LANG", "qx_QZ.UTF-8"),
            text("LC_ALL", "qx_QZ"),
            text("SystemRoot", r"C:\QxzWindows"),
            text("windir", r"C:\QxzWindows"),
            text("TEMP", r"C:\QxzTemp"),
            text("TMP", r"C:\QxzTmp"),
            text("PATHEXT", ".QXZ;.EXE"),
            text("Path", r"C:\qxz\bin"),
            text("LANG", "qz_QX.UTF-8"),
        ];
        let kept = retained(snapshot(&[]), KeyCase::Insensitive);
        assert!(
            kept == without_case_full,
            "where names compare without case, the full snapshot keeps other than exactly the \
             entries of the fifteen names in every spelling, in order, both LANG entries and \
             each value as given"
        );
        assert!(
            has_pathext(&kept),
            "where names compare without case, PATHEXT is dropped"
        );

        let without_case_partial = vec![
            text("PATH", "/qxz/bin:/qxz/usr/bin"),
            text("http_proxy", "http://one.proxy.qxz.invalid:3128"),
            text("HTTP_PROXY", "http://two.proxy.qxz.invalid:3128"),
            text("all_proxy", "socks5://five.proxy.qxz.invalid:1080"),
            text("ALL_PROXY", "socks5://six.proxy.qxz.invalid:1080"),
            text("no_proxy", ""),
            text("NO_PROXY", "localhost,.qxz.invalid"),
            text("SSL_CERT_FILE", "/qxz/tls/cert.pem"),
            (OsString::from("SSL_CERT_DIR"), nontext()),
            text("LANG", "qx_QZ.UTF-8"),
            text("LC_ALL", "qx_QZ"),
            text("SystemRoot", r"C:\QxzWindows"),
            text("TEMP", r"C:\QxzTemp"),
            text("TMP", r"C:\QxzTmp"),
            text("PATHEXT", ".QXZ;.EXE"),
            text("Path", r"C:\qxz\bin"),
            text("LANG", "qz_QX.UTF-8"),
        ];
        let kept_partial = retained(snapshot(&omitted), KeyCase::Insensitive);
        assert!(
            kept_partial == without_case_partial,
            "where names compare without case, a snapshot without three of the names keeps \
             other than exactly the entries of the rest, in order and as given"
        );
        assert!(
            !kept_partial.is_empty() && lost(KeyCase::Insensitive, &kept, &kept_partial) == 3,
            "where names compare without case, the partial snapshot keeps no entry or lacks \
             other than exactly three of the names the full one keeps, a name counted once \
             however many entries or spellings it has"
        );
        assert!(
            retained(Vec::new(), KeyCase::Insensitive).is_empty(),
            "where names compare without case, an empty snapshot keeps an entry"
        );
    }

    #[test]
    fn billing_curl_composes_the_filtered_request() {
        let text = |name: &str, value: &str| (OsString::from(name), OsString::from(value));
        let transport = CurlTransport::from_snapshot(vec![
            text("QXZ_UNRELATED_NAME", "qxz-unrelated-value"),
            text("https_proxy", "http://proxy.qxz.invalid:3128"),
            text("PATH", "/qxz/bin"),
            text("QXZ_SYNTHETIC_API_KEY", "qxz-synthetic-secret"),
            text("HOME", "/qxz/home"),
            text("LANG", "qx_QZ.UTF-8"),
            text("GIT_NO_REPLACE_OBJECTS", "0"),
            text("GIT_WORK_TREE", "/qxz/tree"),
            text("SSLKEYLOGFILE", "/qxz/tls/keys.log"),
            text("SystemRoot", r"C:\QxzWindows"),
            text("GIT_CONFIG_PARAMETERS", "'qxz.key'='qxz-value'"),
            text("NO_PROXY", "localhost,.qxz.invalid"),
        ]);
        let asked = transport
            .runner_request(&request("qxz-synthetic-key"))
            .expect("the request is sendable");
        let environment = transport.runner.environment();
        assert!(
            environment.case() == KeyCase::current(),
            "the transport's environment compares names other than as this platform does"
        );
        let composed = environment
            .compose(
                &asked.role,
                asked.agent.as_ref(),
                asked.credential_profile.as_deref(),
                &asked.command.env,
            )
            .expect("the request's overlay sets no reserved name");
        let expected = match KeyCase::current() {
            KeyCase::Sensitive => vec![
                text("https_proxy", "http://proxy.qxz.invalid:3128"),
                text("LANG", "qx_QZ.UTF-8"),
                text("NO_PROXY", "localhost,.qxz.invalid"),
                text("PATH", "/qxz/bin"),
                text("GIT_NO_REPLACE_OBJECTS", "1"),
            ],
            KeyCase::Insensitive => vec![
                text("https_proxy", "http://proxy.qxz.invalid:3128"),
                text("LANG", "qx_QZ.UTF-8"),
                text("SystemRoot", r"C:\QxzWindows"),
                text("NO_PROXY", "localhost,.qxz.invalid"),
                text("PATH", "/qxz/bin"),
                text("GIT_NO_REPLACE_OBJECTS", "1"),
            ],
        };
        assert!(
            composed == expected,
            "curl's environment is other than exactly the retained entries in order, then the \
             PATH the composer reserves, then the runner's own GIT_NO_REPLACE_OBJECTS"
        );
        assert!(
            composed
                .iter()
                .filter(|(name, _)| name.as_os_str() == OsStr::new("GIT_NO_REPLACE_OBJECTS"))
                .map(|(_, value)| value.as_os_str())
                .eq([OsStr::new("1")]),
            "curl's environment holds other than one GIT_NO_REPLACE_OBJECTS, the runner's 1"
        );
    }
}
