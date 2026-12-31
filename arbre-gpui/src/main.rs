mod atlas;
mod config;
mod connectors;
mod edits;
mod enrich;
mod filae;
mod gedcom;
mod geneanet;
mod geo;
mod mcp;
mod model;
mod portable;
mod privacy;
mod records;
mod services;
mod ui;
mod view_model;
mod workshop;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, bail};
use gpui::{
    App, AppContext, Bounds, TaskExt, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use gpui_platform::application;
use model::{PersonId, Tree};
use ui::GenealogyApp;

struct CliOptions {
    database: Option<PathBuf>,
    root: Option<PersonId>,
    check: bool,
    view: Option<ui::ViewMode>,
}

impl CliOptions {
    fn parse(arguments: impl Iterator<Item = String>) -> Result<Option<Self>> {
        let mut database = None;
        let mut root = None;
        let mut check = false;
        let mut view = None;
        let mut arguments = arguments.peekable();

        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "-h" | "--help" => {
                    print_usage();
                    return Ok(None);
                }
                "--check" => check = true,
                "--vue" => {
                    let value = arguments.next().context("--vue attend le nom d’une vue")?;
                    view = Some(
                        ui::ViewMode::from_key(&value)
                            .with_context(|| format!("Vue inconnue : {value}\n\n{}", usage()))?,
                    );
                }
                "--racine" => {
                    let value = arguments
                        .next()
                        .context("--racine attend un identifiant de personne")?;
                    root = Some(
                        value
                            .parse::<PersonId>()
                            .with_context(|| format!("Identifiant invalide : {value}"))?,
                    );
                }
                _ if argument.starts_with('-') => {
                    bail!("Option inconnue : {argument}\n\n{}", usage())
                }
                _ => {
                    if database.is_some() {
                        bail!("Un seul chemin de base est accepté\n\n{}", usage());
                    }
                    database = Some(PathBuf::from(argument));
                }
            }
        }

        Ok(Some(Self {
            database,
            root,
            check,
            view,
        }))
    }
}

/// Folder of the database, which also holds the images of the records.
pub(crate) fn database_folder(database: &Path) -> &Path {
    match database.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    }
}

/// Folder first shown when saving next to `file`.
pub(crate) fn save_folder(file: Option<&Path>) -> PathBuf {
    file.map(database_folder)
        .filter(|folder| *folder != Path::new("."))
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn usage() -> &'static str {
    "Usage : arbre-gpui [OPTIONS] [CHEMIN_DB]\n\
     \n\
     Options :\n\
       --racine ID   Personne affichée au démarrage (personne racine ou premier identifiant)\n\
       --vue NOM     Vue ouverte au démarrage : famille, ascendance, descendance, sablier,\n\
                     eventail, eventail-descendants, frise, actes, carte, parente, preuves,\n\
                     statistiques, filae\n\
       --check       Lire la base et afficher ses statistiques sans ouvrir de fenêtre\n\
       -h, --help    Afficher cette aide\n\
     \n\
     Ordre de résolution de CHEMIN_DB :\n\
       1. argument positionnel CHEMIN_DB\n\
       2. variable d’environnement CHEMIN_DB\n\
       3. dernière base ouverte (arbre-gpui.json)\n\
       4. arbre.db à côté de l’exécutable ou dans les dossiers parents\n\
       5. sinon, ouverture de l’écran d’accueil"
}

fn print_usage() {
    println!("{}", usage());
}

fn main() -> Result<()> {
    match run() {
        Err(error) if portable::show_error(&format!("{error:#}")) => std::process::exit(1),
        result => result,
    }
}

fn run() -> Result<()> {
    let Some(cli) = CliOptions::parse(std::env::args().skip(1))? else {
        return Ok(());
    };
    let (mut app_config, config_warning) = config::AppConfig::load();
    let env_database = std::env::var_os("CHEMIN_DB")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let explicit_db = cli.database.is_some() || env_database.is_some();
    let resolved_db = config::resolve_startup_database(
        cli.database,
        env_database,
        &app_config,
        portable::find("arbre.db"),
    );

    if cli.check {
        let Some(db_path) = resolved_db else {
            bail!(
                "Aucune base trouvée. Passez CHEMIN_DB ou créez une base :\n  \
                 python recherche-genealogique/scripts/genealogie.py init arbre.db"
            );
        };
        if !db_path.is_file() {
            bail!("Base introuvable : {}", db_path.display());
        }
        return run_check(&db_path, cli.root);
    }

    let (startup_db, startup_tree, startup_root, startup_error) = match resolved_db {
        Some(path) if explicit_db && !path.is_file() => {
            bail!(
                "Base introuvable : {}\n\nPlacez votre base arbre.db à côté de l’application, ou \
                 glissez un fichier .db sur elle. Pour en créer une :\n  \
                 python recherche-genealogique/scripts/genealogie.py init arbre.db\n  \
                 python recherche-genealogique/scripts/genealogie.py importer mon_arbre.ged arbre.db",
                path.display()
            );
        }
        Some(path) if path.is_file() => {
            match services::validate_database(&path).and_then(|()| Tree::load(&path)) {
                Ok(tree) => {
                    let root = match cli.root {
                        Some(id) => {
                            if tree.person(id).is_none() {
                                bail!("La personne racine {id} n’existe pas dans la base");
                            }
                            Some(id)
                        }
                        None => tree.default_racine().or_else(|| tree.first_person_id()),
                    };
                    app_config.record_opened(&path);
                    let _ = app_config.save();
                    (Some(path), Arc::new(tree), root, None)
                }
                Err(error) if explicit_db => return Err(error),
                Err(error) => (
                    None,
                    Arc::new(Tree::empty()),
                    None,
                    Some(format!("{error:#}")),
                ),
            }
        }
        _ => (None, Arc::new(Tree::empty()), None, None),
    };

    let startup_error = startup_error.or(config_warning);
    let initial_view = cli.view;
    // Phase 1 MCP : serveur de lecture seule actif tant que l'application
    // tourne avec une base ouverte. Un échec (port occupé…) ne bloque pas l'UI.
    let mcp_handle = startup_db.as_deref().and_then(|db| match mcp::start(db) {
        Ok(handle) => Some(handle),
        Err(erreur) => {
            eprintln!("Serveur MCP non démarré : {erreur:#}");
            None
        }
    });
    portable::close_own_console();
    application().run(move |cx: &mut App| {
        let _mcp_handle = mcp_handle;
        gpui_component::init(cx);
        ui::init(cx);
        let bounds = Bounds::centered(None, size(px(1280.), px(860.)), cx);
        let tree = Arc::clone(&startup_tree);
        let startup_db = startup_db.clone();
        let app_config = app_config.clone();
        let startup_error = startup_error.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Maximized(bounds)),
                window_min_size: Some(size(px(960.), px(640.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Arbre généalogique".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                // Windows maximizes the window while GPUI is still creating it and
                // that resize is missed: read the size again on the first frame,
                // otherwise a window opened in the background keeps a blank band.
                window.on_next_frame(|window, cx| window.bounds_changed(cx));
                let tree = Arc::clone(&tree);
                let startup_db = startup_db.clone();
                let app_config = app_config.clone();
                let startup_error = startup_error.clone();
                cx.new(|cx| {
                    let app = cx.new(|cx| {
                        let mut app = GenealogyApp::new(
                            window,
                            cx,
                            tree,
                            startup_db,
                            startup_root,
                            app_config,
                        );
                        if let Some(error) = startup_error {
                            app.set_status_error(error);
                        }
                        app
                    });
                    if let Some(view) = initial_view {
                        app.update(cx, |app, cx| app.show_view(view, cx));
                    }
                    gpui_component::Root::new(app, window, cx)
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    Ok(())
}

fn run_check(db_path: &Path, requested_root: Option<PersonId>) -> Result<()> {
    services::validate_database(db_path)?;
    let tree = Tree::load(db_path)?;
    println!("Base lue en lecture seule : {}", db_path.display());
    println!(
        "{} personnes · {} événements (toutes lignes) · {} relations (tous types)",
        tree.len(),
        tree.event_count,
        tree.relation_count
    );
    if tree.is_empty() {
        println!("Base vide (0 personne) : contrôle OK.");
        return Ok(());
    }
    let proofs = view_model::ProofIndex::build(&tree);
    if let Some(root) = requested_root
        .or_else(|| tree.default_racine())
        .or_else(|| tree.first_person_id())
    {
        let ancestors = view_model::ancestor_coverage(&tree, &proofs, root);
        println!(
            "Ascendance du n° {root} : {} lien(s) parent-enfant, dont {} lus sur un acte",
            ancestors.public, ancestors.read
        );
    }
    println!(
        "Preuves personnes (événements propres) : {} A · {} B · {} C · {} niveau(x) non reconnu(s) · {} sans preuve courante",
        proofs.people.a,
        proofs.people.b,
        proofs.people.c,
        proofs.people.unrecognized,
        proofs.people.unlinked
    );
    println!(
        "Preuves événements rattachés à une personne : {} A · {} B · {} C · {} niveau(x) non reconnu(s) · {} sans preuve courante",
        proofs.events.a,
        proofs.events.b,
        proofs.events.c,
        proofs.events.unrecognized,
        proofs.events.unlinked
    );
    println!(
        "Preuves relations parent/conjoint aux extrémités valides : {} A · {} B · {} C · {} niveau(x) non reconnu(s) · {} sans preuve courante",
        proofs.relations.a,
        proofs.relations.b,
        proofs.relations.c,
        proofs.relations.unrecognized,
        proofs.relations.unlinked
    );
    let alerts = view_model::coherence_alerts(&tree);
    let contradictions = alerts
        .iter()
        .filter(|alert| alert.severity == view_model::AlertSeverity::Contradiction)
        .count();
    println!(
        "Alertes de cohérence (C) : {} contradictions · {} à revoir",
        contradictions,
        alerts.len() - contradictions
    );
    let records = records::Records::build(&tree, database_folder(db_path));
    println!(
        "Actes lus (A) : {} dont {} avec image",
        records.list.len(),
        records.with_image()
    );
    for kind in records::RecordKind::ALL {
        let count = records
            .list
            .iter()
            .filter(|record| record.kind == kind)
            .count();
        println!("  {} : {count}", kind.label());
    }
    match geo::GeoData::load_default() {
        Ok(geo) => {
            let mut exact = 0;
            let mut approximate = 0;
            let mut ambiguous = 0;
            let mut not_found = 0;
            for place in view_model::raw_place_counts(&tree).keys() {
                match geo.locate(place) {
                    geo::GeoMatch::Exact { .. } => exact += 1,
                    geo::GeoMatch::Approximate { .. } => approximate += 1,
                    geo::GeoMatch::Ambiguous { .. } => ambiguous += 1,
                    geo::GeoMatch::NotFound { .. } => not_found += 1,
                }
            }
            println!(
                "Géodonnées hors ligne : {} lieux P/S · {} frontières",
                geo.places().len(),
                geo.boundaries().len()
            );
            println!(
                "Correspondances (niveau {}) : {} exactes · {} approximatives · {} ambiguës · {} non trouvées",
                geo::CERTAINTY_LEVEL,
                exact,
                approximate,
                ambiguous,
                not_found
            );
        }
        Err(error) => eprintln!("Géodonnées indisponibles : {error:#}"),
    }
    Ok(())
}
