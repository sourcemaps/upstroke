use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::agent::{AgentAdapter, AuthState, Caps};
use crate::capacity::Pool;
use crate::error::UpstrokeError;
use crate::runner::{
    CallParts, InvocationId, ProbeTarget, RunFuture, Runner, RunnerCall, RunnerError, RunnerRequest,
};
use crate::topology::events::{RunnerKind, RunnerPolicy};
use crate::workspace_manager::ComposedCommonDir;

use super::super::identity::PreflightIdentities;

pub(super) const CLAUDE_CODE_OAUTH_TOKEN: &str = "CLAUDE_CODE_OAUTH_TOKEN";

const SIGN_IN_CHECKED: &[&str] = &[crate::agent::claude::ADAPTER_ID];

pub(in crate::engine::topology) const MAX_ACCOUNTS_PER_AGENT: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProfiledPool {
    pool: String,
    agent: String,
    profile: PathBuf,
}

impl ProfiledPool {
    fn of(pool: &Pool) -> Option<Self> {
        let profile = pool.profile.as_ref()?;
        Some(Self {
            pool: pool.name.clone(),
            agent: pool.agent.clone(),
            profile: PathBuf::from(profile),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::engine::topology) enum Account {
    Default { pool: Option<String> },
    Profile { pool: String, profile: PathBuf },
}

impl Account {
    pub(in crate::engine::topology) fn of_agent(
        pools: &[Pool],
        agent: &str,
    ) -> Result<Vec<Self>, UpstrokeError> {
        let mut accounts: Vec<Self> = Vec::new();
        for pool in pools.iter().filter(|pool| pool.agent == agent) {
            let profile = pool.profile.as_deref().map(Path::new);
            if accounts.iter().any(|listed| listed.profile() == profile) {
                continue;
            }
            if accounts.len() >= MAX_ACCOUNTS_PER_AGENT {
                return Err(too_many_accounts(agent));
            }
            accounts.push(match profile {
                Some(profile) => Self::Profile {
                    pool: pool.name.clone(),
                    profile: profile.to_path_buf(),
                },
                None => Self::Default {
                    pool: Some(pool.name.clone()),
                },
            });
        }
        if accounts.is_empty() {
            accounts.push(Self::Default { pool: None });
        }
        Ok(accounts)
    }

    fn profile(&self) -> Option<&Path> {
        match self {
            Self::Default { .. } => None,
            Self::Profile { profile, .. } => Some(profile),
        }
    }
}

pub(in crate::engine) fn coordinator_environment(key: &str) -> Option<OsString> {
    crate::util::claude_oauth_token_env(key)
}

pub(in crate::engine::topology) fn refuse_unusable_profiles(
    pools: &[Pool],
    policy: &RunnerPolicy,
    environment: fn(&str) -> Option<OsString>,
) -> Result<(), UpstrokeError> {
    let profiled: Vec<ProfiledPool> = pools.iter().filter_map(ProfiledPool::of).collect();
    let Some(first) = profiled.first() else {
        return Ok(());
    };
    if policy.kind == RunnerKind::Container {
        return Err(profile_refused(&format!(
            "pool `{}` names the credential profile `{}`, and a profile is supported on the \
             host runner only; this run's runner is the container runner",
            first.pool,
            first.profile.display()
        )));
    }
    for pool in &profiled {
        if pool.agent != crate::agent::claude::ADAPTER_ID {
            return Err(profile_refused(&format!(
                "pool `{}` names the credential profile `{}` for agent `{}`, and this stage \
                 supports Claude Code's profile only (agent `{}`)",
                pool.pool,
                pool.profile.display(),
                pool.agent,
                crate::agent::claude::ADAPTER_ID
            )));
        }
        if !pool.profile.is_absolute() {
            return Err(profile_refused(&format!(
                "pool `{}` names the credential profile `{}`, which is a relative path; each \
                 task runs in its own directory, so a relative path would name a different \
                 directory for each process, and `~` is not expanded; give the profile as an \
                 absolute path",
                pool.pool,
                pool.profile.display()
            )));
        }
        let problem = match std::fs::metadata(&pool.profile) {
            Ok(metadata) if metadata.is_dir() => continue,
            Ok(_) => "which is not a directory".to_owned(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                "which does not exist".to_owned()
            }
            Err(error) => format!("which cannot be inspected: {error}"),
        };
        return Err(profile_refused(&format!(
            "pool `{}` names the credential profile directory `{}`, {problem}",
            pool.pool,
            pool.profile.display()
        )));
    }
    if environment(CLAUDE_CODE_OAUTH_TOKEN).is_some() {
        return Err(profile_refused(&format!(
            "`{CLAUDE_CODE_OAUTH_TOKEN}` is set in this coordinator's environment, and a token \
             overrides a profile's credentials, so the run would not use the profile pool `{}` \
             names (`{}`); unset it to run under the profile",
            first.pool,
            first.profile.display()
        )));
    }
    Ok(())
}

fn profile_refused(what: &str) -> UpstrokeError {
    UpstrokeError::Refused {
        message: format!(
            "pre-flight: {what}. No agent CLI was started and no event was appended; correct \
             the pools file or the environment and run the same command again"
        ),
    }
}

pub(super) fn refused(policy: &RunnerPolicy, what: &str) -> UpstrokeError {
    let boundary = match policy.image.as_ref() {
        Some(image) => format!(
            "the recorded image `{}` (id `{}`)",
            image.reference, image.id
        ),
        None => "this host".to_owned(),
    };
    UpstrokeError::Refused {
        message: format!(
            "pre-flight: {what}. It was probed inside {boundary}, which is the only observation \
             of shell and CLI availability inside this run's boundary; nothing was spawned for \
             the run and no recovery event was appended, so the run is resumable"
        ),
    }
}

#[derive(Debug)]
pub(in crate::engine::topology) enum SignIn {
    SignedOut(UpstrokeError),
    Undiscovered(UpstrokeError),
}

impl SignIn {
    pub(in crate::engine::topology) fn into_error(self) -> UpstrokeError {
        match self {
            Self::SignedOut(error) | Self::Undiscovered(error) => error,
        }
    }
}

pub(in crate::engine::topology) fn refuse_signed_out(
    agent: &str,
    adapter: &dyn AgentAdapter,
    caps: &Caps,
    through: &dyn Runner,
    accounts: &[Account],
) -> Result<(), SignIn> {
    if !SIGN_IN_CHECKED.contains(&agent) {
        return Ok(());
    }
    for (further, account) in (0..).zip(accounts) {
        let discovered = if further == 0 && account.profile().is_none() {
            adapter.discover(through, caps)
        } else {
            let under = UnderPool {
                boundary: through,
                profile: account.profile(),
                further,
            };
            adapter.discover(&under, caps)
        };
        let discovery = discovered.map_err(SignIn::Undiscovered)?;
        signed_in(agent, account, discovery.auth)?;
    }
    Ok(())
}

fn too_many_accounts(agent: &str) -> UpstrokeError {
    UpstrokeError::Refused {
        message: format!(
            "pre-flight: agent `{agent}`'s pools use more than {MAX_ACCOUNTS_PER_AGENT} distinct \
             accounts (credential profiles, with the default account counting as one), and \
             pre-flight checks the sign-in of at most {MAX_ACCOUNTS_PER_AGENT} accounts per \
             agent. Nothing was spawned for the run and no event was appended; give the agent's \
             pools at most {MAX_ACCOUNTS_PER_AGENT} distinct accounts and run the same command \
             again"
        ),
    }
}

fn signed_in(agent: &str, account: &Account, auth: AuthState) -> Result<(), SignIn> {
    match auth {
        AuthState::NotAuthenticated => Err(SignIn::SignedOut(signed_out(agent, account))),
        AuthState::Authenticated | AuthState::Unknown => Ok(()),
    }
}

fn signed_out(agent: &str, account: &Account) -> UpstrokeError {
    let claude_code = agent == crate::agent::claude::ADAPTER_ID;
    let default_login = || {
        if claude_code {
            "`claude auth login`".to_owned()
        } else {
            "with the agent's own CLI".to_owned()
        }
    };
    let settings = if claude_code {
        " The check loads no user, project or local settings, as a worker loads none, so a \
         credential that only a settings file supplies does not count."
    } else {
        ""
    };
    let (account, login) = match account {
        Account::Profile { pool, profile } => (
            format!(
                "pool `{pool}`'s account, the credential profile directory `{}`",
                profile.display()
            ),
            if claude_code {
                format!(
                    "`claude auth login` with `CLAUDE_CONFIG_DIR` set to `{}`",
                    profile.display()
                )
            } else {
                format!("with the agent's own CLI, under `{}`", profile.display())
            },
        ),
        Account::Default { pool: Some(pool) } => (
            format!(
                "pool `{pool}`'s account, as `{pool}` names no credential profile, so it runs \
                 under the agent's default account"
            ),
            default_login(),
        ),
        Account::Default { pool: None } => (
            "its default account, as no pool of this run names it".to_owned(),
            default_login(),
        ),
    };
    UpstrokeError::Refused {
        message: format!(
            "pre-flight: agent `{agent}` is not signed in under {account}; its sign-in discovery \
             reported no signed-in account.{settings} Nothing was spawned for the run and no \
             event was appended; run the same command again once that account is signed in \
             ({login})"
        ),
    }
}

struct UnderPool<'a> {
    boundary: &'a dyn Runner,
    profile: Option<&'a Path>,
    further: u32,
}

impl UnderPool<'_> {
    fn under(&self, request: &RunnerRequest) -> Result<RunnerRequest, UpstrokeError> {
        let mut under = request.clone();
        if let Some(profile) = self.profile {
            under = under.with_credential_profile(profile.to_path_buf());
        }
        if self.further == 0 {
            return Ok(under);
        }
        let InvocationId::Probe {
            target: ProbeTarget::Agent(agent),
            ordinal,
        } = &request.invocation
        else {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "`{}` is not an agent probe; a pool's sign-in discovery runs agent probes \
                     only, and only an agent probe has a further pool's identity to take",
                    request.invocation
                ),
            });
        };
        under.invocation =
            PreflightIdentities::further_pool(agent.as_str(), self.further, *ordinal)?;
        Ok(under)
    }
}

impl Runner for UnderPool<'_> {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        let under = match self.under(request) {
            Ok(under) => under,
            Err(error) => {
                return Box::pin(std::future::ready(Err(RunnerError::never_started(
                    &request.invocation,
                    error,
                ))));
            }
        };
        Box::pin(async move {
            let CallParts {
                cancellation,
                leases,
                spawn,
                container,
                input_marker,
            } = call.into_parts();
            let mut relent = RunnerCall::new(cancellation).holding_cleanup_leases(leases);
            if let Some(spawn) = spawn {
                relent = relent.observed_by(spawn);
            }
            if let Some(container) = container {
                relent = relent.observed_in_container_by(container);
            }
            if let Some(marker) = input_marker {
                relent = relent.holding_input_until(marker);
            }
            self.boundary.run(&under, relent).await
        })
    }

    fn composed_common_dir(&self, request: &RunnerRequest) -> ComposedCommonDir {
        match self.under(request) {
            Ok(under) => self.boundary.composed_common_dir(&under),
            Err(_) => self.boundary.composed_common_dir(request),
        }
    }
}
