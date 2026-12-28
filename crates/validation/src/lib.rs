//! Scientific reference scenes (`REF-01..REF-12`), pvlib 629-case SPA validation & version pins,
//! cross-provider candidate invariants, data-quality suites (`DQ-01..DQ-12`), and metamorphic properties.

pub mod fixtures;

#[cfg(test)]
mod candidate_invariants;
#[cfg(test)]
mod data_quality;
#[cfg(test)]
mod pvlib;
#[cfg(test)]
mod ref_phase3_4;
#[cfg(test)]
mod ref_phase5_7;
#[cfg(test)]
mod ref_scenes;
