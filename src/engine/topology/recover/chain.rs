pub mod censused;
pub mod certified;
pub mod locks;
pub mod rebuilt;
pub mod records;
pub mod root;

pub use barrier::BarrierHeld;
pub use censused::{CensusSeams, ResumeCensused};
pub use certified::PreflightCertified;
pub use locks::LocksHeld;
pub use rebuilt::RunnerRebuilt;
pub use records::RecordsVerified;
pub use root::RootDerived;

pub mod barrier {
    use super::records::RecordsVerified;
    use crate::error::UpstrokeError;
    use crate::events::log::StablePrefix;
    use crate::runner::container::census::{
        PrefixBytes, PrefixReplay, PrefixReread, PrefixSync, StablePrefixBarrier,
    };
    use crate::topology::fold::TopologyFold;

    #[derive(Debug)]
    pub struct BarrierHeld {
        records: RecordsVerified,
        log: crate::events::log::EventLog,
        #[allow(dead_code)]
        bytes: Vec<u8>,
        events: Vec<crate::topology::events::TopologyEvent>,
        fold: TopologyFold,
        barrier: StablePrefixBarrier,
    }

    impl BarrierHeld {
        pub fn from(records: RecordsVerified, prefix: StablePrefix) -> Result<Self, UpstrokeError> {
            let (log, bytes, events, fold) = prefix.into_log_and_fold();
            let measured = PrefixBytes::of(&bytes);
            let barrier = StablePrefixBarrier::establish(
                PrefixSync {
                    synced_len: measured.len,
                },
                &PrefixReread {
                    first: measured.clone(),
                    second: measured.clone(),
                },
                &PrefixReplay { replayed: measured },
            )?;
            Ok(Self {
                events,
                records,
                log,
                bytes,
                fold,
                barrier,
            })
        }

        #[must_use]
        pub fn records(&self) -> &RecordsVerified {
            &self.records
        }

        #[must_use]
        pub fn into_log_fold_and_records(
            self,
        ) -> (crate::events::log::EventLog, TopologyFold, RecordsVerified) {
            (self.log, self.fold, self.records)
        }

        #[must_use]
        pub fn fold(&self) -> &TopologyFold {
            &self.fold
        }

        #[must_use]
        pub fn events(&self) -> &[crate::topology::events::TopologyEvent] {
            &self.events
        }

        #[must_use]
        #[allow(dead_code)]
        pub fn bytes(&self) -> &[u8] {
            &self.bytes
        }

        #[must_use]
        pub fn stable_prefix_barrier(&self) -> StablePrefixBarrier {
            self.barrier.clone()
        }

        pub(in crate::engine::topology::recover) fn writer(
            &mut self,
        ) -> (
            &mut crate::events::log::EventLog,
            &mut TopologyFold,
            &mut Vec<crate::topology::events::TopologyEvent>,
        ) {
            (&mut self.log, &mut self.fold, &mut self.events)
        }
    }
}
