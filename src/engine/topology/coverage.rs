mod claims;

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::topology::effects::{
    EffectSiteId, EntryPhase, Evidence, EvidenceLabel, ExpectedResidue, FaultRegistry, HookHarness,
    HookPhase, Host, RegistryEntry, RegistryError, SamplingRecord, SyntheticRecord,
};

use crate::observations::ObservationRecord;

pub const REGISTRY_JSON: &str = "effects/sequential-registry.json";
pub use self::claims::CLAIMS;

pub fn load_observations(dir: &Path) -> Result<Vec<ObservationRecord>, String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("cannot read `{}`: {error}", dir.display()))?;
    let mut records: Vec<ObservationRecord> = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|error| format!("cannot list `{}`: {error}", dir.display()))?
            .path();
        if path.extension().is_none_or(|extension| extension != "json")
            || path.file_name().and_then(|name| name.to_str())
                == Some(crate::effects::SEQUENTIAL_RESIDUE_HISTOGRAM_JSON)
        {
            continue;
        }
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("cannot read `{}`: {error}", path.display()))?;
        let record: ObservationRecord = serde_json::from_slice(&bytes).map_err(|error| {
            format!("`{}` is not an observation record: {error}", path.display())
        })?;
        match records.iter_mut().find(|held| held.test == record.test) {
            Some(held) => held.merge(record),
            None => records.push(record),
        }
    }
    records.sort_by(|a, b| a.test.cmp(&b.test));
    Ok(records)
}

#[must_use]
pub fn harness_from(records: &[ObservationRecord]) -> HookHarness {
    let mut harness = HookHarness::new();
    for record in records {
        for seen in &record.reached {
            if let HookPhase::Point { .. } = seen.phase {
                harness.hook(seen.site, seen.phase);
            }
        }
        for seen in &record.observed {
            match seen.phase {
                HookPhase::Before | HookPhase::After => {
                    harness.hook(seen.site, seen.phase);
                }
                HookPhase::Point { point, mode } => {
                    if harness.arm(seen.site, point, mode).is_ok() {
                        harness.hook(seen.site, seen.phase);
                        harness.disarm();
                    }
                }
            }
        }
        for sequence in &record.fast_sequences {
            harness.begin_fast_sequence(&sequence.name);
            for name in &sequence.touched {
                if let Ok(site) = EffectSiteId::from_name(name) {
                    harness.hook(site, HookPhase::Before);
                }
            }
            harness.end_fast_sequence();
        }
    }
    harness
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claim {
    pub site: EffectSiteId,
    pub phase: EntryPhase,
    pub test: &'static str,
}

impl Claim {
    #[must_use]
    pub fn hook_phase(&self) -> Option<HookPhase> {
        match self.phase {
            EntryPhase::Before => Some(HookPhase::Before),
            EntryPhase::After => Some(HookPhase::After),
            EntryPhase::Point { point, mode } => Some(HookPhase::Point { point, mode }),
            EntryPhase::Residue { .. } | EntryPhase::NoExecution => None,
        }
    }
}

#[must_use]
pub fn hook_entry(claim: &Claim) -> RegistryEntry {
    let semantics = claim.site.semantics(claim.phase);
    RegistryEntry {
        site: claim.site,
        phase: claim.phase,
        order: claim.site.observable_orders().first().copied(),
        fault_row: claim.site.fault_row(),
        expected_residue: ExpectedResidue {
            rows: semantics.rows,
            detail: semantics.artifact.detail().to_owned(),
        },
        resume_action: semantics.action.text().to_owned(),
        label: EvidenceLabel::ExecutionObserved,
        evidence: Evidence::Executed {
            test: claim.test.to_owned(),
            passed: true,
        },
    }
}

#[must_use]
pub fn required_phases(site: EffectSiteId, host: Host) -> Vec<EntryPhase> {
    let mut phases = vec![EntryPhase::Before, EntryPhase::After];
    for point in site.sub_effects() {
        if !point.platform().required_on(host) {
            continue;
        }
        for mode in point.modes() {
            phases.push(EntryPhase::Point {
                point: *point,
                mode: *mode,
            });
        }
    }
    phases
}

pub fn registry_of(claims: &[Claim]) -> Result<FaultRegistry, RegistryError> {
    let mut registry = FaultRegistry::new();
    for claim in claims {
        registry.insert(hook_entry(claim))?;
    }
    Ok(registry)
}

pub fn frozen_sampling_n(declarations: &str, site: EffectSiteId) -> Result<Option<u32>, String> {
    let document: serde_json::Value = serde_json::from_str(declarations)
        .map_err(|error| format!("the residue declarations do not parse: {error}"))?;
    let name = site.name();
    let Some(sites) = document.get("sites").and_then(serde_json::Value::as_array) else {
        return Err("the residue declarations carry no `sites`".to_owned());
    };
    for declared in sites {
        if declared.get("site").and_then(serde_json::Value::as_str) == Some(name.as_str()) {
            let n = declared
                .get("sampling_n")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| format!("`{name}` declares no `sampling_n`"))?;
            return u32::try_from(n)
                .map(Some)
                .map_err(|_| format!("`{name}`'s `sampling_n` does not fit"));
        }
    }
    Ok(None)
}

pub const ADAPTER_UNIT_TEST_MODULES: &[&str] = &[
    "workspace_manager::hooks::tests::",
    "engine::topology::seams::tests::",
    "runner::contract::tests::",
];

#[must_use]
pub fn is_funnel_execution(test: &str) -> bool {
    !ADAPTER_UNIT_TEST_MODULES
        .iter()
        .any(|module| test.starts_with(module))
}

#[must_use]
pub fn inventory() -> Vec<EffectSiteId> {
    EffectSiteId::claimed()
}

pub const FAST_PATH_TEST: &str = "engine::topology::integrate::tests::fast_path_publishes_exact_candidate_without_staging_or_proposal_object";

pub const FAST_SEQUENCES: &[&str] = &["s0", "exact-base-fast"];

#[must_use]
pub fn no_execution_entries() -> Vec<RegistryEntry> {
    inventory()
        .into_iter()
        .filter(|site| site.skipped_on_fast_path())
        .map(|site| {
            let semantics = site.semantics(EntryPhase::NoExecution);
            RegistryEntry {
                site,
                phase: EntryPhase::NoExecution,
                order: None,
                fault_row: site.fault_row(),
                expected_residue: ExpectedResidue {
                    rows: semantics.rows,
                    detail: semantics.artifact.detail().to_owned(),
                },
                resume_action: semantics.action.text().to_owned(),
                label: EvidenceLabel::ExecutionObserved,
                evidence: Evidence::NotExecuted {
                    test: FAST_PATH_TEST.to_owned(),
                    passed: true,
                    sequences: FAST_SEQUENCES
                        .iter()
                        .map(|sequence| (*sequence).to_owned())
                        .collect(),
                },
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResidueEvidence {
    pub synthetic: Vec<(EffectSiteId, Vec<SyntheticRecord>)>,
    pub sampling: Vec<(EffectSiteId, SamplingRecord)>,
}

#[derive(Debug, Deserialize)]
struct SyntheticFile {
    sites: Vec<SyntheticSite>,
}

#[derive(Debug, Deserialize)]
struct SyntheticSite {
    site: String,
    synthetic: Vec<SyntheticRecord>,
}

#[derive(Debug, Deserialize)]
struct HistogramFile {
    sites: Vec<HistogramSite>,
}

#[derive(Debug, Deserialize)]
struct HistogramSite {
    site: String,
    n: u32,
    none: u32,
    internal: u32,
    after: u32,
    unclassified: u32,
    recovered: bool,
}

#[derive(Debug, Deserialize)]
struct DeclarationsFile {
    sites: Vec<DeclaredSite>,
}

#[derive(Debug, Deserialize)]
struct DeclaredSite {
    site: String,
    sampling_n: u32,
}

impl ResidueEvidence {
    pub fn declared(synthetic_json: &str, declarations_json: &str) -> Result<Self, String> {
        let mut evidence = Self::parse(synthetic_json, &[])?;
        let declared: DeclarationsFile = serde_json::from_str(declarations_json)
            .map_err(|error| format!("the residue declarations do not parse: {error}"))?;
        for site in declared.sites {
            let id = EffectSiteId::from_name(&site.site).map_err(|error| error.to_string())?;
            evidence.sampling.push((
                id,
                SamplingRecord {
                    n: site.sampling_n,
                    histogram: crate::topology::effects::ClassHistogram::default(),
                    unclassified: 0,
                    recovered: true,
                },
            ));
        }
        Ok(evidence)
    }

    pub fn parse(synthetic_json: &str, histograms: &[&str]) -> Result<Self, String> {
        let synthetic: SyntheticFile = serde_json::from_str(synthetic_json)
            .map_err(|error| format!("the synthetic evidence does not parse: {error}"))?;
        let mut evidence = Self::default();
        for site in synthetic.sites {
            let id = EffectSiteId::from_name(&site.site).map_err(|error| error.to_string())?;
            evidence.synthetic.push((id, site.synthetic));
        }
        for histogram in histograms {
            let parsed: HistogramFile = serde_json::from_str(histogram)
                .map_err(|error| format!("a residue histogram does not parse: {error}"))?;
            for site in parsed.sites {
                let id = EffectSiteId::from_name(&site.site).map_err(|error| error.to_string())?;
                if evidence.sampling.iter().any(|(held, _)| *held == id) {
                    return Err(format!("`{}` is sampled by two histograms", site.site));
                }
                evidence.sampling.push((
                    id,
                    SamplingRecord {
                        n: site.n,
                        histogram: crate::topology::effects::ClassHistogram {
                            none: site.none,
                            internal: site.internal,
                            after: site.after,
                        },
                        unclassified: site.unclassified,
                        recovered: site.recovered,
                    },
                ));
            }
        }
        Ok(evidence)
    }

    fn synthetic_of(&self, site: EffectSiteId) -> Option<&[SyntheticRecord]> {
        self.synthetic
            .iter()
            .find(|(held, _)| *held == site)
            .map(|(_, records)| records.as_slice())
    }

    fn sampling_of(&self, site: EffectSiteId) -> Option<SamplingRecord> {
        self.sampling
            .iter()
            .find(|(held, _)| *held == site)
            .map(|(_, record)| *record)
    }
}

pub fn residue_entries(evidence: &ResidueEvidence) -> Result<Vec<RegistryEntry>, String> {
    let mut entries = Vec::new();
    for site in inventory() {
        for class in site.residue_classes() {
            let phase = EntryPhase::Residue { class: *class };
            let semantics = site.semantics(phase);
            let synthetic = evidence
                .synthetic_of(site)
                .ok_or_else(|| format!("`{site}` has no synthetic evidence"))?
                .to_vec();
            let sampling = evidence
                .sampling_of(site)
                .ok_or_else(|| format!("`{site}` has no sampling record"))?;
            entries.push(RegistryEntry {
                site,
                phase,
                order: site.observable_orders().first().copied(),
                fault_row: site.fault_row(),
                expected_residue: ExpectedResidue {
                    rows: semantics.rows,
                    detail: semantics.artifact.detail().to_owned(),
                },
                resume_action: semantics.action.text().to_owned(),
                label: EvidenceLabel::RecoveryProven,
                evidence: Evidence::RecoveryProven {
                    synthetic,
                    sampling,
                },
            });
        }
    }
    Ok(entries)
}

pub fn registry(evidence: &ResidueEvidence) -> Result<FaultRegistry, String> {
    let mut registry = registry_of(CLAIMS).map_err(|error| error.to_string())?;
    for entry in residue_entries(evidence)? {
        registry.insert(entry).map_err(|error| error.to_string())?;
    }
    for entry in no_execution_entries() {
        registry.insert(entry).map_err(|error| error.to_string())?;
    }
    Ok(registry)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryDocument {
    pub note: String,
    pub range: Vec<String>,
    pub hosts: Vec<String>,
    pub fast_sequences: Vec<String>,
    pub entries: Vec<RegistryEntry>,
}

pub fn registry_document(evidence: &ResidueEvidence) -> Result<RegistryDocument, String> {
    Ok(RegistryDocument {
        note: "decisions.fault_injection_registry, ST-07 for the sequential topology over the \
               full claimed inventory (every Topology- and Shared-scoped site effect_sites.json \
               generates): one entry per site x hook phase x parent-side point x injection \
               mode, built through FaultRegistry::insert, each naming the committed test the \
               suite's observation export shows executing it; one recovery-proven entry per \
               residue class, its synthetic records from effects/residue-synthetic.json and its \
               sampling record from effects/residue-histogram.json or from \
               residue-histogram-sequential.json beside the observation export (the histogram \
               counts are the machine-varying half: they are what the files held when this \
               document was regenerated, the pin compares everything but them, and the merge \
               check reads the files); and one no-execution record per site the exact-base \
               fast path \
               skips, naming every fast sequence the export records. The Windows-only points \
               of Process.Spawn name the tests that execute them on that host; `hosts` lists \
               both, and the merge check on each host holds the document to the points that \
               host requires. The frozen sampling N a \
               recovery-proven entry cites is effects/residue-classes.json's \
               (SWEEP-BIJECTION-005)."
            .to_owned(),
        range: inventory().into_iter().map(EffectSiteId::name).collect(),
        hosts: Host::ALL
            .iter()
            .map(|host| host.name().to_owned())
            .collect(),
        fast_sequences: FAST_SEQUENCES
            .iter()
            .map(|sequence| (*sequence).to_owned())
            .collect(),
        entries: registry(evidence)?.entries().to_vec(),
    })
}

pub fn registry_json(evidence: &ResidueEvidence) -> Result<String, String> {
    let document = registry_document(evidence)?;
    serde_json::to_string_pretty(&document)
        .map(|json| format!("{json}\n"))
        .map_err(|error| error.to_string())
}

#[must_use]
pub fn without_histograms(mut document: RegistryDocument) -> RegistryDocument {
    for entry in &mut document.entries {
        if let Evidence::RecoveryProven { sampling, .. } = &mut entry.evidence {
            sampling.histogram = crate::topology::effects::ClassHistogram::default();
        }
    }
    document
}

#[must_use]
pub fn check_frozen_n(entries: &[RegistryEntry], declarations: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for entry in entries {
        let Evidence::RecoveryProven { sampling, .. } = &entry.evidence else {
            continue;
        };
        match frozen_sampling_n(declarations, entry.site) {
            Ok(Some(frozen)) if frozen == sampling.n => {}
            Ok(Some(frozen)) => problems.push(format!(
                "`{}`'s recovery-proven entry cites n = {}, and the declarations freeze {frozen}",
                entry.site.name(),
                sampling.n
            )),
            Ok(None) => problems.push(format!(
                "`{}` carries a recovery-proven entry and the declarations freeze no N for it",
                entry.site.name()
            )),
            Err(error) => problems.push(error),
        }
    }
    problems
}

#[cfg(test)]
mod tests;
