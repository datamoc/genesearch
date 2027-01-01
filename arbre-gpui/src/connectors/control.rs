//! Contrôle coopératif d'une synchronisation par site (UI ou MCP).
//!
//! `suspend` met le worker en attente au prochain point de contrôle,
//! `resume` le réveille, `stop` le fait sortir au prochain point de contrôle.
//! Une requête HTTP en cours ne peut pas être interrompue : l'arrêt est
//! effectif avant la requête suivante, sans déconnexion du site.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use super::Site;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct State {
    suspended: bool,
    stop_requested: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlStatus {
    Active,
    Suspended,
    StopRequested,
}

impl ControlStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Suspended => "SUSPENDED",
            Self::StopRequested => "STOP_REQUESTED",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlError;

impl fmt::Display for ControlError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("Arrêt de la synchronisation demandé par l'utilisateur.")
    }
}

impl std::error::Error for ControlError {}

struct Cell {
    state: Mutex<State>,
    changed: Condvar,
}

static CELLS: OnceLock<Mutex<HashMap<Site, Arc<Cell>>>> = OnceLock::new();

fn cell(site: Site) -> Arc<Cell> {
    let cells = CELLS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cells = cells.lock().unwrap_or_else(|e| e.into_inner());
    cells
        .entry(site)
        .or_insert_with(|| {
            Arc::new(Cell {
                state: Mutex::new(State::default()),
                changed: Condvar::new(),
            })
        })
        .clone()
}

fn lock(cell: &Cell) -> std::sync::MutexGuard<'_, State> {
    cell.state.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn status(site: Site) -> ControlStatus {
    let cell = cell(site);
    let state = lock(&cell);
    if state.stop_requested {
        ControlStatus::StopRequested
    } else if state.suspended {
        ControlStatus::Suspended
    } else {
        ControlStatus::Active
    }
}

pub fn suspend(site: Site) -> ControlStatus {
    let cell = cell(site);
    lock(&cell).suspended = true;
    status(site)
}

pub fn resume(site: Site) -> ControlStatus {
    let cell = cell(site);
    {
        let mut state = lock(&cell);
        state.suspended = false;
        state.stop_requested = false;
    }
    cell.changed.notify_all();
    status(site)
}

pub fn stop(site: Site) -> ControlStatus {
    let cell = cell(site);
    {
        let mut state = lock(&cell);
        state.stop_requested = true;
        state.suspended = false;
    }
    cell.changed.notify_all();
    status(site)
}

/// Réinitialise le contrôle au démarrage ou après un arrêt consommé.
pub fn reset(site: Site) {
    let cell = cell(site);
    *lock(&cell) = State::default();
    cell.changed.notify_all();
}

/// Point de contrôle coopératif : bloque pendant une suspension, retourne une
/// erreur une fois pour une demande d'arrêt. L'arrêt est ainsi consommé par le
/// worker qui l'a vu, sans bloquer les prochains jobs du site.
pub fn checkpoint(site: Site) -> Result<(), ControlError> {
    let cell = cell(site);
    let mut state = lock(&cell);
    loop {
        if state.stop_requested {
            state.stop_requested = false;
            state.suspended = false;
            return Err(ControlError);
        }
        if !state.suspended {
            return Ok(());
        }
        state = cell
            .changed
            .wait(state)
            .unwrap_or_else(|e| e.into_inner());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    static SERIE: Mutex<()> = Mutex::new(());

    #[test]
    fn suspend_blocks_checkpoint_until_resume() {
        let _garde = SERIE.lock().unwrap_or_else(|e| e.into_inner());
        reset(Site::Filae);
        assert_eq!(suspend(Site::Filae), ControlStatus::Suspended);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(checkpoint(Site::Filae));
        });
        assert!(rx.recv_timeout(Duration::from_millis(60)).is_err());
        resume(Site::Filae);
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)), Ok(Ok(())));
        reset(Site::Filae);
    }

    #[test]
    fn stop_is_consumed_by_the_next_checkpoint() {
        let _garde = SERIE.lock().unwrap_or_else(|e| e.into_inner());
        reset(Site::Geneanet);
        assert_eq!(stop(Site::Geneanet), ControlStatus::StopRequested);
        assert_eq!(checkpoint(Site::Geneanet), Err(ControlError));
        assert_eq!(status(Site::Geneanet), ControlStatus::Active);
        assert_eq!(checkpoint(Site::Geneanet), Ok(()));
        reset(Site::Geneanet);
    }
}
