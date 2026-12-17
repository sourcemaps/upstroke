use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use super::strict;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerKind {
    Host,
    Container,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunnerContract {
    HostV1,
    ContainerV1,
}

impl RunnerContract {
    pub fn kind(self) -> RunnerKind {
        match self {
            Self::HostV1 => RunnerKind::Host,
            Self::ContainerV1 => RunnerKind::Container,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageIdentity {
    pub reference: String,
    pub id: String,
    #[serde(deserialize_with = "strict::required")]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MountSourceKind {
    Directory,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "platform", rename_all = "snake_case", deny_unknown_fields)]
pub enum MountSourceIdentity {
    Unix {
        kind: MountSourceKind,
        device: u64,
        inode: u64,
    },
    Windows {
        kind: MountSourceKind,
        volume_serial: u64,
        file_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedMount {
    pub source: String,
    pub target: String,
    pub read_only: bool,
    pub source_identity: MountSourceIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerPolicy {
    pub kind: RunnerKind,
    pub policy: RunnerContract,
    #[serde(deserialize_with = "strict::required")]
    pub image: Option<ImageIdentity>,
    #[serde(deserialize_with = "strict::required")]
    pub credential_volumes: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<RecordedMount>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunnerField {
    Kind,
    Policy,
    ImagePresence,
    ImageReference,
    ImageId,
    ImageDigest,
    CredentialVolumes,
    Mounts,
}

impl fmt::Display for RunnerField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Kind => "runner kind",
            Self::Policy => "runner policy",
            Self::ImagePresence => "presence of an image record",
            Self::ImageReference => "image reference",
            Self::ImageId => "image id",
            Self::ImageDigest => "image digest",
            Self::CredentialVolumes => "credential volume set",
            Self::Mounts => "configured mount set",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunnerRecordDefect {
    ContractDoesNotMatchKind,
    ContainerWithoutImage,
    ImageNotIdentified,
    ContainerWithoutCredentialVolumes,
    HostWithContainerFields,
    MountRecordMalformed,
}

impl fmt::Display for RunnerRecordDefect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ContractDoesNotMatchKind => {
                "the recorded policy version does not belong to the recorded runner kind"
            }
            Self::ContainerWithoutImage => {
                "a container runner without an image record: nothing names what executed"
            }
            Self::ImageNotIdentified => {
                "the image record has no reference or no runtime id, so it cannot be re-established"
            }
            Self::ContainerWithoutCredentialVolumes => {
                "a container runner without a credential-volume record (an empty set is a record)"
            }
            Self::HostWithContainerFields => {
                "a host runner carrying an image, credential volumes or mounts it could not have \
                 used"
            }
            Self::MountRecordMalformed => {
                "a recorded mount whose target is not an absolute container path, whose source \
                 is not absolute in its identity's platform syntax, or whose file id is not 32 \
                 lowercase hex digits, or a mount list whose targets are not strictly ordered, \
                 so the boundary it names cannot be rebuilt as recorded"
            }
        })
    }
}

fn recorded_mount_is_well_formed(mount: &RecordedMount) -> bool {
    mount.target.starts_with('/')
        && match &mount.source_identity {
            MountSourceIdentity::Unix { .. } => mount.source.starts_with('/'),
            MountSourceIdentity::Windows { file_id, .. } => {
                matches!(
                    mount.source.as_bytes(),
                    [letter, b':', b'\\', ..] if letter.is_ascii_alphabetic()
                ) && !mount.source.contains('/')
                    && file_id.len() == 32
                    && file_id
                        .bytes()
                        .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
            }
        }
}

impl RunnerPolicy {
    pub fn completeness(&self) -> Result<(), RunnerRecordDefect> {
        if self.policy.kind() != self.kind {
            return Err(RunnerRecordDefect::ContractDoesNotMatchKind);
        }
        match self.kind {
            RunnerKind::Host => {
                if self.image.is_some()
                    || self.credential_volumes.is_some()
                    || !self.mounts.is_empty()
                {
                    return Err(RunnerRecordDefect::HostWithContainerFields);
                }
            }
            RunnerKind::Container => {
                let image = self
                    .image
                    .as_ref()
                    .ok_or(RunnerRecordDefect::ContainerWithoutImage)?;
                if image.reference.is_empty() || image.id.is_empty() {
                    return Err(RunnerRecordDefect::ImageNotIdentified);
                }
                if self.credential_volumes.is_none() {
                    return Err(RunnerRecordDefect::ContainerWithoutCredentialVolumes);
                }
                let ordered = self
                    .mounts
                    .windows(2)
                    .all(|pair| matches!(pair, [first, second] if first.target < second.target));
                if !ordered || !self.mounts.iter().all(recorded_mount_is_well_formed) {
                    return Err(RunnerRecordDefect::MountRecordMalformed);
                }
            }
        }
        Ok(())
    }

    pub fn difference(&self, other: &Self) -> Option<RunnerField> {
        if self.kind != other.kind {
            return Some(RunnerField::Kind);
        }
        if self.policy != other.policy {
            return Some(RunnerField::Policy);
        }
        match (&self.image, &other.image) {
            (Some(mine), Some(theirs)) => {
                if mine.reference != theirs.reference {
                    return Some(RunnerField::ImageReference);
                }
                if mine.id != theirs.id {
                    return Some(RunnerField::ImageId);
                }
                if mine.digest != theirs.digest {
                    return Some(RunnerField::ImageDigest);
                }
            }
            (None, None) => {}
            _ => return Some(RunnerField::ImagePresence),
        }
        if self.credential_volumes != other.credential_volumes {
            return Some(RunnerField::CredentialVolumes);
        }
        if self.mounts != other.mounts {
            return Some(RunnerField::Mounts);
        }
        None
    }
}
