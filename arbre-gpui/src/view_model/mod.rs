//! Modèles de vue : branches, preuves, éventail, timeline, statistiques,
//! parenté et alertes de cohérence.

mod alertes;
mod branches;
mod fan;
mod parente;
mod preuves;
mod statistiques;
mod timeline;

pub use alertes::*;
pub use branches::*;
pub use fan::*;
pub use parente::*;
pub use preuves::*;
pub use statistiques::*;
pub use timeline::*;

pub use crate::model::extract_year;

#[cfg(test)]
mod tests;
