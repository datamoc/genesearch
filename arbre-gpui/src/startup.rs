//! Lecture de la base au démarrage, isolée de l'écran animé.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Result, bail};

use crate::{
    config::AppConfig,
    connectors, filae, mcp, services,
    model::{PersonId, Tree},
    ui::ViewMode,
};

/// Les éléments nécessaires au démarrage, transmis au thread de lecture.
pub struct StartupRequest {
    pub database: Option<PathBuf>,
    pub explicit: bool,
    pub root: Option<PersonId>,
    pub view: Option<ViewMode>,
    pub config: AppConfig,
    pub warning: Option<String>,
}

pub(crate) struct StartupResult {
    pub(crate) tree: Arc<Tree>,
    pub(crate) database: Option<PathBuf>,
    pub(crate) root: Option<PersonId>,
    pub(crate) error: Option<String>,
    pub(crate) config: AppConfig,
    pub(crate) view: Option<ViewMode>,
}

fn empty_result(
    config: AppConfig,
    view: Option<ViewMode>,
    error: Option<String>,
) -> StartupResult {
    StartupResult {
        tree: Arc::new(Tree::empty()),
        database: None,
        root: None,
        error,
        config,
        view,
    }
}

pub(crate) fn load_startup(request: StartupRequest) -> Result<StartupResult> {
    let StartupRequest {
        database,
        explicit,
        root,
        view,
        mut config,
        warning,
    } = request;
    let Some(path) = database else {
        return Ok(empty_result(config, view, warning));
    };
    if explicit && !path.is_file() {
        bail!(
            "Base introuvable : {}\n\nPlacez votre base arbre.db à côté de l’application, ou \
             glissez un fichier .db sur elle. Pour en créer une :\n  \
             python recherche-genealogique/scripts/genealogie.py init arbre.db\n  \
             python recherche-genealogique/scripts/genealogie.py importer mon_arbre.ged arbre.db",
            path.display()
        );
    }
    match services::validate_database(&path).and_then(|()| Tree::load(&path)) {
        Ok(tree) => {
            let root = match root {
                Some(id) => {
                    if tree.person(id).is_none() {
                        bail!("La personne racine {id} n’existe pas dans la base");
                    }
                    Some(id)
                }
                None => tree.default_racine().or_else(|| tree.first_person_id()),
            };
            config.record_opened(&path);
            let _ = config.save();
            recover_and_start_mcp(&path);
            Ok(StartupResult {
                tree: Arc::new(tree),
                database: Some(path),
                root,
                error: warning,
                config,
                view,
            })
        }
        Err(error) if explicit => Err(error),
        Err(error) => Ok(empty_result(
            config,
            view,
            Some(format!("{error:#}")),
        )),
    }
}

fn recover_and_start_mcp(db: &Path) {
    match connectors::recover_all(db) {
        Ok(recovered) => {
            if recovered.contains(&connectors::Site::Filae) {
                let _ = filae::sync::clear_progress(db);
            }
            for site in recovered {
                eprintln!("Synchronisation {} récupérée après redémarrage", site.label());
            }
        }
        Err(error) => eprintln!("Récupération des synchronisations impossible : {error:#}"),
    }
    if let Err(error) = mcp::start(db) {
        eprintln!("Serveur MCP non démarré : {error:#}");
    }
}
