mod geo;
mod model;
mod portable;
mod records;
mod ui;
mod view_model;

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

struct Config {
    database: PathBuf,
    root: Option<PersonId>,
    check: bool,
    view: Option<ui::ViewMode>,
}

impl Config {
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
            database: database.unwrap_or_else(default_database_path),
            root,
            check,
            view,
        }))
    }
}

fn default_database_path() -> PathBuf {
    portable::find("arbre.db").unwrap_or_else(|| PathBuf::from("arbre.db"))
}

/// Folder of the database, which also holds the images of the records.
pub(crate) fn database_folder(database: &Path) -> &Path {
    match database.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    }
}

fn usage() -> &'static str {
    "Usage : arbre-gpui [OPTIONS] [CHEMIN_DB]\n\
     \n\
     Options :\n\
       --racine ID   Personne affichée au démarrage (premier identifiant par défaut)\n\
       --vue NOM     Vue ouverte au démarrage : famille, ascendance, descendance, sablier,\n\
                     eventail, eventail-descendants, frise, actes, carte, parente, preuves,\n\
                     statistiques\n\
       --check       Lire la base et afficher ses statistiques sans ouvrir de fenêtre\n\
       -h, --help    Afficher cette aide\n\
     \n\
     Sans CHEMIN_DB, l’application cherche arbre.db dans le dossier courant, à côté\n\
     d’elle, puis dans les dossiers au-dessus."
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
    let Some(config) = Config::parse(std::env::args().skip(1))? else {
        return Ok(());
    };
    if !config.database.is_file() {
        bail!(
            "Base introuvable : {}\n\nPlacez votre base arbre.db à côté de l’application, ou glissez \
             un fichier .db sur elle. Pour en créer une :\n  \
             python recherche-genealogique/scripts/genealogie.py init arbre.db\n  \
             python recherche-genealogique/scripts/genealogie.py importer mon_arbre.ged arbre.db",
            config.database.display()
        );
    }
    let tree = Arc::new(Tree::load(&config.database)?);

    if config.check {
        println!("Base lue en lecture seule : {}", config.database.display());
        println!(
            "{} personnes · {} événements (toutes lignes) · {} relations (tous types)",
            tree.len(),
            tree.event_count,
            tree.relation_count
        );
        let proofs = view_model::ProofIndex::build(&tree);
        if let Some(root) = config.root.or_else(|| tree.first_person_id()) {
            let ancestors = view_model::ancestor_coverage(&tree, &proofs, root);
            println!(
                "Ascendance du n° {root} : {} lien(s) parent-enfant lus sur un acte sur {}, plus {} privé(s)",
                ancestors.read, ancestors.public, ancestors.private
            );
        }
        println!(
            "Preuves personnes (événements propres) : {} A · {} B · {} C · {} niveau(x) non reconnu(s) · {} privé(s) · {} sans preuve courante",
            proofs.people.a,
            proofs.people.b,
            proofs.people.c,
            proofs.people.unrecognized,
            proofs.people.private,
            proofs.people.unlinked
        );
        println!(
            "Preuves événements rattachés à une personne : {} A · {} B · {} C · {} niveau(x) non reconnu(s) · {} privé(s) · {} sans preuve courante",
            proofs.events.a,
            proofs.events.b,
            proofs.events.c,
            proofs.events.unrecognized,
            proofs.events.private,
            proofs.events.unlinked
        );
        println!(
            "Preuves relations parent/conjoint aux extrémités valides : {} A · {} B · {} C · {} niveau(x) non reconnu(s) · {} privé(s) · {} sans preuve courante",
            proofs.relations.a,
            proofs.relations.b,
            proofs.relations.c,
            proofs.relations.unrecognized,
            proofs.relations.private,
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
        let records = records::Records::build(&tree, database_folder(&config.database));
        println!(
            "Actes lus (A) : {} dont {} avec image · {} masqué(s), personne privée",
            records.list.len(),
            records.with_image(),
            records.private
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
        return Ok(());
    }

    let initial_root = match config.root {
        Some(id) => {
            if tree.person(id).is_none() {
                bail!("La personne racine {id} n’existe pas dans la base");
            }
            id
        }
        None => tree.first_person_id().with_context(|| {
            format!(
                "La base ne contient aucune personne. Importez un arbre :\n  \
                     python recherche-genealogique/scripts/genealogie.py importer mon_arbre.ged {}",
                config.database.display()
            )
        })?,
    };
    let database_label = config.database.display().to_string();
    let initial_view = config.view;

    portable::close_own_console();
    application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        ui::init(cx);
        let bounds = Bounds::centered(None, size(px(1280.), px(860.)), cx);
        let tree = Arc::clone(&tree);
        let database_label = database_label.clone();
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
                let tree = Arc::clone(&tree);
                let database_label = database_label.clone();
                cx.new(|cx| {
                    let app = cx.new(|cx| {
                        GenealogyApp::new(window, cx, tree, database_label, initial_root)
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
