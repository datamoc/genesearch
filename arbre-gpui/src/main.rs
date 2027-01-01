mod atlas;
mod chronicle;
mod config;
mod connectors;
mod filae;
mod gedcom;
mod geneanet;
mod geo;
mod loading;
mod mcp;
mod model;
mod portable;
mod privacy;
mod records;
mod services;
mod startup;
mod ui;
mod view_model;

use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use model::{PersonId, Tree};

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

/// A file of the database folder named by the database itself. Refuses anything
/// that could lead elsewhere (`..`, other drive, network path) without touching
/// the disk: opening `\\\\server\\share` would already send the Windows login.
pub(crate) fn inside_folder(folder: &Path, file: &str) -> Option<PathBuf> {
    let file = file.trim().replace('\\', "/");
    let path = Path::new(&file);
    let plain = path
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    (!file.is_empty() && !file.contains(':') && plain).then(|| folder.join(path))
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
                     eventail, eventail-descendants, frise, actes, recits, carte, parente, preuves,\n\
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
    let (app_config, config_warning) = config::AppConfig::load();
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

    loading::run(loading::StartupRequest {
        database: resolved_db,
        explicit: explicit_db,
        root: cli.root,
        view: cli.view,
        config: app_config,
        warning: config_warning,
    })?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_named_by_the_database_stays_in_its_folder() {
        let folder = Path::new("base");
        let inside = |file| inside_folder(folder, file);
        assert_eq!(
            inside(" travail\\acte 1.jpg "),
            Some(folder.join("travail/acte 1.jpg"))
        );
        assert!(inside("./vue.jpg").is_some());
        for file in [
            "",
            "../secret.jpg",
            "travail/../../secret.jpg",
            "/etc/vue.jpg",
            "C:\\vue.jpg",
            "C:vue.jpg",
            "\\\\serveur\\partage\\vue.jpg",
            "//serveur/partage/vue.jpg",
            "\\\\?\\C:\\vue.jpg",
        ] {
            assert_eq!(inside(file), None, "{file}");
        }
    }
}
