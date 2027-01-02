//! Catalogue séparé des documents en ligne (`travail/documents.db`).
//!
//! Les outils de lecture (`chercher_documents`, `documents_a_lire`,
//! `documents_etat`, `document_details`, `documents_journal`) ouvrent ce
//! fichier en `READ_ONLY`. Les écritures (`enregistrer_document` à l'unité,
//! `importer_documents` par lot) utilisent le droit d'agent de l'application
//! principale, mais leur verrou, leur sauvegarde et leur journal restent dans
//! `documents.db` : aucune transaction ne traverse les deux bases. L'import
//! par lot applique toutes ses lignes dans une unique transaction atomique.
//! La recherche plain texte interroge les textes déjà enregistrés dans
//! `vues.texte`, sans lancer d'OCR. Un indice OCR ou index reste une piste :
//! la relecture de l'acte est nécessaire pour une preuve. Le catalogue ne
//! contient pas de niveau de preuve ; `vues.source_id` est seulement un lien
//! vers `arbre.db`.

use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use rmcp::model::{JsonObject, Tool};
use rusqlite::{
    Connection, OptionalExtension, Transaction, params, params_from_iter, types::Value as SqlValue,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::mcp::{ecriture, preparation, server::schema, tools, verrou::Verrou};
use crate::model;
use crate::services;

pub const OUTILS_ECRITURE: [&str; 2] = ["enregistrer_document", "importer_documents"];

/// Nombre maximal de lignes acceptées par un appel `importer_documents`.
const MAX_LIGNES_IMPORT: usize = 200;

const MAX_CLE: usize = 200;
const MAX_CHEMIN: usize = 500;
const MAX_URL: usize = 2_000;
const MAX_TEXTE: usize = 20_000;
const MAX_NOTE: usize = 2_000;
const MAX_EXTRAIT: usize = 500;

/// Archives reconnues comme contenant des images. Seul le zip est ouvert ;
/// pour les autres, le nom de l'image est noté sans être vérifié.
const EXTENSIONS_ARCHIVE: [&str; 7] = [".zip", ".7z", ".rar", ".tar", ".tar.gz", ".tgz", ".cbz"];
/// Entre l'archive et le nom de l'image : `F:/registre.zip!/vue_0082.jpg`.
const DANS_ARCHIVE: &str = "!/";

/// Chemin du catalogue : `<dossier de arbre.db>/travail/documents.db`.
/// `ARBRE_DOCUMENTS_DB` permet une installation particularisée ; un chemin
/// relatif à cette variable part du dossier de la base principale.
pub fn chemin_catalogue(db: &Path) -> PathBuf {
    if let Some(valeur) = std::env::var_os("ARBRE_DOCUMENTS_DB")
        && !valeur.is_empty()
    {
        let chemin = PathBuf::from(valeur);
        return if chemin.is_absolute() {
            chemin
        } else {
            crate::database_folder(db).join(chemin)
        };
    }
    crate::database_folder(db)
        .join("travail")
        .join("documents.db")
}

fn meme_fichier(gauche: &Path, droite: &Path) -> bool {
    match (std::fs::canonicalize(gauche), std::fs::canonicalize(droite)) {
        (Ok(gauche), Ok(droite)) => gauche == droite,
        _ => gauche == droite,
    }
}

fn page_arg(args: &Option<JsonObject>) -> Result<i64> {
    match args.as_ref().and_then(|args| args.get("page")) {
        None => Ok(1),
        Some(valeur) => {
            let page = valeur.as_i64().context("paramètre page entier requis")?;
            ensure!(page >= 1, "paramètre page doit être positif");
            Ok(page)
        }
    }
}

fn option_texte_simple(args: &Option<JsonObject>, cle: &str, max: usize) -> Result<Option<String>> {
    let texte = preparation::texte_optionnel(args, cle, max)?;
    if let Some(ref texte) = texte {
        ensure!(
            !texte.chars().any(char::is_control),
            "paramètre {cle} : caractères de contrôle refusés"
        );
    }
    Ok(texte)
}

fn option_enum(
    args: &Option<JsonObject>,
    cle: &str,
    max: usize,
    choix: &[&str],
) -> Result<Option<String>> {
    let valeur = option_texte_simple(args, cle, max)?;
    if let Some(ref texte) = valeur {
        ensure!(
            choix.contains(&texte.as_str()),
            "paramètre {cle} doit valoir {}",
            choix.join(", ")
        );
    }
    Ok(valeur)
}

fn nombre_vues(args: &Option<JsonObject>) -> Result<Option<i64>> {
    match args.as_ref().and_then(|args| args.get("nb_vues")) {
        None | Some(Value::Null) => Ok(None),
        Some(valeur) => {
            let nombre = valeur.as_i64().context("paramètre nb_vues entier requis")?;
            ensure!(nombre >= 0, "paramètre nb_vues doit être positif ou nul");
            Ok(Some(nombre))
        }
    }
}

fn verifier_syntaxe_fichier(brut: &str) -> Result<String> {
    let chemin = brut.trim();
    ensure!(!chemin.is_empty(), "paramètre fichier vide");
    ensure!(
        chemin.chars().count() <= MAX_CHEMIN,
        "paramètre fichier trop long (max {MAX_CHEMIN} caractères)"
    );
    ensure!(
        !chemin.chars().any(char::is_control),
        "paramètre fichier : caractères de contrôle refusés"
    );
    let normalize = chemin.replace('\\', "/");
    ensure!(
        !normalize.contains("://"),
        "paramètre fichier : URL refusée, utiliser url_image"
    );
    // Le simple accès à \\serveur\partage enverrait l'identité Windows à ce serveur.
    ensure!(
        !normalize.starts_with("//"),
        "paramètre fichier : chemin réseau refusé, utiliser une lettre de lecteur"
    );
    if chemin.as_bytes().get(1) == Some(&b':') {
        ensure!(
            matches!(chemin.as_bytes().get(2), Some(b'/') | Some(b'\\')),
            "paramètre fichier : chemin de lecteur relatif refusé"
        );
    }
    if let Some((_, membre)) = separer_archive(chemin) {
        ensure!(
            !membre.is_empty()
                && !membre.contains('\\')
                && !membre
                    .split('/')
                    .any(|partie| matches!(partie, "" | "." | "..")),
            "paramètre fichier : nom d'image invalide après « {DANS_ARCHIVE} »"
        );
    }
    Ok(chemin.to_string())
}

fn est_archive(chemin: &str) -> bool {
    let chemin = chemin.to_lowercase();
    EXTENSIONS_ARCHIVE.iter().any(|ext| chemin.ends_with(ext))
}

/// Sépare `archive.zip!/image.jpg` ; `None` pour un fichier ordinaire.
fn separer_archive(chemin: &str) -> Option<(&str, &str)> {
    chemin
        .match_indices(DANS_ARCHIVE)
        .map(|(i, _)| (&chemin[..i], &chemin[i + DANS_ARCHIVE.len()..]))
        .find(|(archive, _)| est_archive(archive))
}

fn hash_valide(texte: &str) -> bool {
    texte.len() == 64 && texte.chars().all(|character| character.is_ascii_hexdigit())
}

#[derive(Clone, Default)]
struct ChampsDocument {
    depot: Option<String>,
    serie: Option<String>,
    titre: Option<String>,
    cote: Option<String>,
    debut: Option<String>,
    fin: Option<String>,
    url: Option<String>,
    nb_vues: Option<i64>,
    statut: Option<String>,
    note: Option<String>,
}

impl ChampsDocument {
    fn est_vide(&self) -> bool {
        self.depot.is_none()
            && self.serie.is_none()
            && self.titre.is_none()
            && self.cote.is_none()
            && self.debut.is_none()
            && self.fin.is_none()
            && self.url.is_none()
            && self.nb_vues.is_none()
            && self.statut.is_none()
            && self.note.is_none()
    }
}

#[derive(Clone, Default)]
struct ChampsVue {
    url_image: Option<String>,
    fichier: Option<String>,
    sha256: Option<String>,
    texte: Option<String>,
    nature: Option<String>,
    lecteur: Option<String>,
    source_id: Option<i64>,
}

impl ChampsVue {
    fn a_contenu(&self) -> bool {
        self.url_image.is_some()
            || self.fichier.is_some()
            || self.sha256.is_some()
            || self.texte.is_some()
            || self.nature.is_some()
            || self.source_id.is_some()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Resultat {
    NonSpecifie,
    Trouve,
    AucunResultat,
}

impl Resultat {
    fn nom(self) -> &'static str {
        match self {
            Resultat::NonSpecifie => "non_specifie",
            Resultat::Trouve => "trouve",
            Resultat::AucunResultat => "aucun_resultat",
        }
    }
}

/// Opération validée, sans effet de bord avant l'approbation UI.
#[derive(Clone)]
pub struct OperationDocument {
    cle: String,
    vue: Option<i64>,
    document: ChampsDocument,
    /// Archive locale qui contient tout le document (`document_acces`).
    archive: Option<String>,
    vue_champs: ChampsVue,
    resultat: Resultat,
}

impl OperationDocument {
    pub fn resume(&self) -> String {
        let vue = self
            .vue
            .map(|numero| format!("vue {numero}"))
            .unwrap_or_else(|| "métadonnées du document".to_string());
        let chemin = self
            .archive
            .as_ref()
            .or(self.vue_champs.fichier.as_ref())
            .map(|chemin| format!(", fichier {}", preparation::tronque(chemin, 200)))
            .unwrap_or_default();
        format!(
            "Catalogue documents : {} ({}), résultat {}{chemin}",
            self.cle,
            vue,
            self.resultat.nom()
        )
    }
}

/// Import par lot validé, sans effet de bord avant l'approbation UI :
/// chaque ligne est une opération d'enregistrement individuelle.
#[derive(Clone)]
pub struct OperationImport {
    operations: Vec<OperationDocument>,
}

impl OperationImport {
    pub fn resume(&self) -> String {
        format!(
            "Catalogue documents : import de {} ligne(s) en une transaction",
            self.operations.len()
        )
    }
}

/// Opération du catalogue validée, quelle que soit l'outil d'écriture.
#[derive(Clone)]
pub enum OperationCatalogue {
    Enregistrer(Box<OperationDocument>),
    Importer(OperationImport),
}

impl OperationCatalogue {
    pub fn resume(&self) -> String {
        match self {
            OperationCatalogue::Enregistrer(operation) => operation.resume(),
            OperationCatalogue::Importer(import) => import.resume(),
        }
    }
}

/// Validation pure des paramètres de `enregistrer_document`.
fn operation_depuis_args(args: &Option<JsonObject>) -> Result<OperationDocument> {
    let cle = preparation::texte(args, "cle", MAX_CLE)?;
    ensure!(
        !cle.chars().any(char::is_control),
        "paramètre cle : caractères de contrôle refusés"
    );
    let vue = preparation::entier_optionnel(args, "vue")?;
    let document = ChampsDocument {
        depot: option_texte_simple(args, "depot", 100)?,
        serie: option_texte_simple(args, "serie", 300)?,
        titre: option_texte_simple(args, "titre", 500)?,
        cote: option_texte_simple(args, "cote", 500)?,
        debut: option_texte_simple(args, "debut", 100)?,
        fin: option_texte_simple(args, "fin", 100)?,
        url: option_texte_simple(args, "url", MAX_URL)?,
        nb_vues: nombre_vues(args)?,
        statut: option_enum(
            args,
            "statut",
            30,
            &["a_lire", "partiel", "lu", "inaccessible"],
        )?,
        note: preparation::texte_optionnel(args, "note", MAX_NOTE)?,
    };
    let archive = option_texte_simple(args, "archive", MAX_CHEMIN)?
        .map(|chemin| verifier_syntaxe_fichier(&chemin))
        .transpose()?;
    if let Some(ref chemin) = archive {
        ensure!(
            est_archive(chemin) && separer_archive(chemin).is_none(),
            "paramètre archive : fichier {} attendu",
            EXTENSIONS_ARCHIVE.join(", ")
        );
    }
    let fichier = option_texte_simple(args, "fichier", MAX_CHEMIN)?
        .map(|chemin| verifier_syntaxe_fichier(&chemin))
        .transpose()?;
    let sha256 = option_texte_simple(args, "sha256", 64)?.map(|hash| hash.to_ascii_lowercase());
    if let Some(ref hash) = sha256 {
        ensure!(
            hash_valide(hash),
            "paramètre sha256 : 64 caractères hexadécimaux requis"
        );
    }
    let vue_champs = ChampsVue {
        url_image: option_texte_simple(args, "url_image", MAX_URL)?,
        fichier,
        sha256,
        texte: preparation::texte_optionnel(args, "texte", MAX_TEXTE)?,
        nature: option_enum(
            args,
            "nature",
            30,
            &["transcription", "index", "resume", "ocr"],
        )?,
        lecteur: option_texte_simple(args, "lecteur", 200)?,
        source_id: preparation::entier_optionnel(args, "source_id")?,
    };
    let resultat_brut = option_enum(args, "resultat", 30, &["trouve", "aucun_resultat"])?;
    let resultat_brut = match resultat_brut.as_deref() {
        None => Resultat::NonSpecifie,
        Some("trouve") => Resultat::Trouve,
        Some("aucun_resultat") => Resultat::AucunResultat,
        Some(_) => bail!("résultat invalide"),
    };
    let contenu_vue = vue_champs.a_contenu();
    let resultat = if vue.is_none() {
        ensure!(
            !contenu_vue && vue_champs.lecteur.is_none() && resultat_brut == Resultat::NonSpecifie,
            "une vue ou un résultat exige le paramètre entier vue"
        );
        ensure!(
            !document.est_vide() || archive.is_some(),
            "aucun champ de document à enregistrer"
        );
        Resultat::NonSpecifie
    } else {
        match resultat_brut {
            Resultat::NonSpecifie if contenu_vue => Resultat::Trouve,
            Resultat::NonSpecifie => {
                bail!("préciser resultat ou fournir au moins un champ de la vue")
            }
            Resultat::Trouve => Resultat::Trouve,
            Resultat::AucunResultat => Resultat::AucunResultat,
        }
    };
    if resultat == Resultat::Trouve {
        ensure!(contenu_vue, "aucun contenu de vue à enregistrer");
        if vue_champs.texte.is_some() {
            ensure!(
                vue_champs.nature.is_some(),
                "nature est requise avec une transcription ou un texte"
            );
        }
    }
    if resultat == Resultat::AucunResultat {
        ensure!(
            vue_champs.texte.is_none()
                && vue_champs.nature.is_none()
                && vue_champs.url_image.is_none()
                && vue_champs.fichier.is_none()
                && vue_champs.sha256.is_none()
                && vue_champs.source_id.is_none(),
            "un résultat négatif n'accepte que la page, le lecteur et les métadonnées du document"
        );
    }
    Ok(OperationDocument {
        cle,
        vue,
        document,
        archive,
        vue_champs,
        resultat,
    })
}

/// Validation pure des paramètres d'un outil d'écriture du catalogue.
pub fn preparer(nom: &str, args: &Option<JsonObject>) -> Result<OperationCatalogue> {
    match nom {
        "enregistrer_document" => Ok(OperationCatalogue::Enregistrer(Box::new(
            operation_depuis_args(args)?,
        ))),
        "importer_documents" => Ok(OperationCatalogue::Importer(preparer_import(args)?)),
        _ => bail!("outil inconnu : {nom}"),
    }
}

/// Validation pure des paramètres de `importer_documents` : chaque ligne du
/// tableau `lignes` est validée comme un appel `enregistrer_document`.
fn preparer_import(args: &Option<JsonObject>) -> Result<OperationImport> {
    let lignes = args
        .as_ref()
        .and_then(|args| args.get("lignes"))
        .and_then(Value::as_array)
        .context("paramètre lignes : tableau d'objets JSON requis")?;
    ensure!(
        !lignes.is_empty(),
        "paramètre lignes : au moins une ligne requise"
    );
    ensure!(
        lignes.len() <= MAX_LIGNES_IMPORT,
        "paramètre lignes : max {MAX_LIGNES_IMPORT} lignes par appel"
    );
    let mut operations = Vec::with_capacity(lignes.len());
    for (index, ligne) in lignes.iter().enumerate() {
        let numero = index + 1;
        let objet = ligne
            .as_object()
            .with_context(|| format!("ligne {numero} : objet JSON requis"))?;
        let operation = operation_depuis_args(&Some(objet.clone()))
            .with_context(|| format!("ligne {numero} invalide"))?;
        operations.push(operation);
    }
    Ok(OperationImport { operations })
}

// ---------------------------------------------------------------------------
// Lectures du catalogue
// ---------------------------------------------------------------------------

fn mots_recherche(texte: &str) -> Result<Vec<String>> {
    let mots: Vec<String> = model::normalize(texte)
        .split(|character: char| {
            character.is_whitespace() || matches!(character, '-' | '\'' | '’' | ',')
        })
        .filter(|mot| !mot.is_empty())
        .map(String::from)
        .collect();
    ensure!(!mots.is_empty(), "aucun mot à rechercher");
    Ok(mots)
}

fn normalise_champs(champs: &[Option<&str>]) -> String {
    model::normalize(
        &champs
            .iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn correspond(mots: &[String], texte: &str) -> bool {
    let texte = model::normalize(texte);
    mots.iter().all(|mot| texte.contains(mot))
}

struct LigneRecherche {
    cle: String,
    cote: Option<String>,
    titre: String,
    debut: Option<String>,
    fin: Option<String>,
    url: Option<String>,
    statut: Option<String>,
    vue: Option<Value>,
    nature: Option<String>,
    fichier: Option<String>,
    url_image: Option<String>,
    source_id: Option<i64>,
    texte: Option<String>,
    archives: Option<String>,
}

impl LigneRecherche {
    fn document(&self) -> String {
        normalise_champs(&[
            Some(self.cle.as_str()),
            self.cote.as_deref(),
            Some(self.titre.as_str()),
            // Identifiant ark seul : le nom du site ramènerait tout le dépôt.
            self.url
                .as_deref()
                .and_then(|u| u.split_once("ark:"))
                .map(|(_, ark)| ark),
            self.archives.as_deref(),
        ])
    }

    /// Nom de l'image, sans son dossier ni son archive.
    fn nom_fichier(&self) -> &str {
        self.fichier
            .as_deref()
            .and_then(|f| f.rsplit('/').next())
            .unwrap_or("")
    }

    fn json(&self, est_vue: bool, extrait: Option<String>) -> Value {
        json!({
            "type": if est_vue { "vue" } else { "document" },
            "cle": self.cle,
            "cote": self.cote,
            "titre": self.titre,
            "debut": self.debut,
            "fin": self.fin,
            "url": self.url,
            "statut": self.statut,
            "vue": if est_vue { self.vue.clone() } else { None },
            "nature": if est_vue { self.nature.clone() } else { None },
            "fichier": if est_vue { self.fichier.clone() } else { None },
            "url_image": if est_vue { self.url_image.clone() } else { None },
            "source_id": if est_vue { self.source_id } else { None },
            "extrait": extrait,
        })
    }
}

/// Recherche plain texte dans les titres et les textes déjà enregistrés,
/// sans lancer d'OCR ; un résultat ne remplace pas la relecture de l'acte.
pub fn chercher_documents(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    chercher_dans(&chemin_catalogue(db), args)
}

fn valeur_json(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Option<Value>> {
    let valeur = row.get::<_, SqlValue>(index)?;
    Ok(match valeur {
        SqlValue::Null => None,
        SqlValue::Integer(nombre) => Some(Value::from(nombre)),
        SqlValue::Real(nombre) => Some(Value::from(nombre)),
        SqlValue::Text(texte) => Some(match texte.parse::<i64>() {
            Ok(nombre) => Value::from(nombre),
            Err(_) => Value::String(texte),
        }),
        SqlValue::Blob(octets) => {
            Some(Value::String(String::from_utf8_lossy(&octets).into_owned()))
        }
    })
}

fn ligne_de_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<LigneRecherche> {
    Ok(LigneRecherche {
        cle: row.get(0)?,
        cote: row.get(1)?,
        titre: row.get(2)?,
        debut: row.get(3)?,
        fin: row.get(4)?,
        url: row.get(5)?,
        statut: row.get(6)?,
        vue: valeur_json(row, 7)?,
        nature: row.get(8)?,
        fichier: row.get(9)?,
        url_image: row.get(10)?,
        source_id: row.get(11)?,
        texte: row.get(12)?,
        archives: row.get(13)?,
    })
}

fn traiter_groupe_recherche(
    groupe: &[LigneRecherche],
    mots: &[String],
    offset: i64,
    fin_page: i64,
    total: &mut i64,
    resultats: &mut Vec<Value>,
) {
    let document_correspond = correspond(mots, &groupe[0].document());
    let mut vue_trouvee = false;
    for ligne in groupe {
        let texte = ligne.texte.as_deref().unwrap_or("");
        if correspond(mots, texte) || correspond(mots, ligne.nom_fichier()) {
            vue_trouvee = true;
            let position = *total;
            *total += 1;
            if position >= offset && position < fin_page {
                let extrait = (!texte.is_empty()).then(|| preparation::tronque(texte, MAX_EXTRAIT));
                resultats.push(ligne.json(true, extrait));
            }
        }
    }
    // Un titre ou une cote qui correspond produit une ligne de document,
    // pas une ligne par vue. Si un texte correspond, ses vues suffisent.
    if document_correspond && !vue_trouvee {
        let position = *total;
        *total += 1;
        if position >= offset && position < fin_page {
            resultats.push(groupe[0].json(false, None));
        }
    }
}

fn chercher_dans(catalogue: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let texte = tools::text_arg(args, "texte")?;
    let mots = mots_recherche(&texte)?;
    let limite = tools::limit_arg(args, "limite", 20)?;
    let page = page_arg(args)?;
    let offset = (page - 1).saturating_mul(limite);
    let fin_page = offset.saturating_add(limite);
    let conn = tools::connect(catalogue)?;
    let archives = if a_des_acces(&conn)? {
        "(SELECT group_concat(substr(a.cle, instr(a.cle, '#archive:') + 9), ' ')\n\
          FROM document_acces a WHERE a.cle_document = d.cle AND a.type = 'archive')"
    } else {
        "NULL"
    };
    let mut statement = conn.prepare(&format!(
        "SELECT d.cle, d.cote, d.titre, d.debut, d.fin, d.url, d.statut,\n\
                v.vue, v.nature, v.fichier, v.url_image, v.source_id, v.texte, {archives}\n\
         FROM documents d\n\
         LEFT JOIN vues v ON v.cle = d.cle\n\
             AND (trim(coalesce(v.texte, '')) <> '' OR v.fichier IS NOT NULL)\n\
         ORDER BY d.debut, d.cle, v.vue",
    ))?;
    let mut rows = statement.query([])?;
    let mut resultats = Vec::new();
    let mut total = 0_i64;
    let mut groupe = Vec::new();
    let mut cle_courante: Option<String> = None;
    while let Some(row) = rows.next()? {
        let ligne = ligne_de_row(row)?;
        if cle_courante
            .as_deref()
            .is_some_and(|cle| cle != ligne.cle.as_str())
        {
            traiter_groupe_recherche(&groupe, &mots, offset, fin_page, &mut total, &mut resultats);
            groupe.clear();
        }
        cle_courante = Some(ligne.cle.clone());
        groupe.push(ligne);
    }
    if !groupe.is_empty() {
        traiter_groupe_recherche(&groupe, &mots, offset, fin_page, &mut total, &mut resultats);
    }
    drop(rows);
    drop(statement);
    let pages = if total == 0 {
        0
    } else {
        (total + limite - 1) / limite
    };
    Ok(json!({
        "resultats": resultats,
        "total": total,
        "page": page,
        "pages": pages,
        "limite": limite,
    }))
}

/// Liste les documents encore à lire, avec filtres facultatifs.
pub fn documents_a_lire(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    a_lire_dans(&chemin_catalogue(db), args)
}

fn a_lire_dans(catalogue: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let depot = option_texte_simple(args, "depot", 100)?;
    let serie = option_texte_simple(args, "serie", 300)?;
    let annee = preparation::entier_optionnel(args, "annee")?;
    if let Some(annee) = annee {
        ensure!(
            annee <= 9999,
            "paramètre annee doit être compris entre 1 et 9999"
        );
    }
    let limite = tools::limit_arg(args, "limite", 50)?;
    let page = page_arg(args)?;
    let offset = (page - 1).saturating_mul(limite);
    let serie_like = serie.map(|texte| format!("%{texte}%"));
    let filtres = "WHERE (?1 IS NULL OR lower(d.depot) = lower(?1))\n\
        AND (?2 IS NULL OR d.serie LIKE ?2)\n\
        AND (?3 IS NULL OR (\n\
            d.debut GLOB '[0-9][0-9][0-9][0-9]*' AND\n\
            cast(substr(d.debut, 1, 4) AS integer) <= ?3 AND\n\
            coalesce(d.fin, d.debut) GLOB '[0-9][0-9][0-9][0-9]*' AND\n\
            cast(substr(coalesce(d.fin, d.debut), 1, 4) AS integer) >= ?3\n\
        ))\n\
        AND d.statut IN ('a_lire', 'partiel')";
    let conn = tools::connect(catalogue)?;
    let total: i64 = conn.query_row(
        &format!("SELECT count(*) FROM documents d {filtres}"),
        params![depot.clone(), serie_like.clone(), annee],
        |row| row.get(0),
    )?;
    let mut statement = conn.prepare(&format!(
        "SELECT d.cle, d.depot, d.serie, d.titre, d.cote, d.debut, d.fin,\n\
                d.url, d.nb_vues, d.statut\n\
         FROM documents d {filtres}\n\
         ORDER BY d.debut, d.cle LIMIT ?4 OFFSET ?5"
    ))?;
    let documents = statement
        .query_map(params![depot, serie_like, annee, limite, offset], |row| {
            Ok(json!({
                "cle": row.get::<_, String>(0)?,
                "depot": row.get::<_, String>(1)?,
                "serie": row.get::<_, Option<String>>(2)?,
                "titre": row.get::<_, String>(3)?,
                "cote": row.get::<_, Option<String>>(4)?,
                "debut": row.get::<_, Option<String>>(5)?,
                "fin": row.get::<_, Option<String>>(6)?,
                "url": row.get::<_, Option<String>>(7)?,
                "nb_vues": row.get::<_, Option<i64>>(8)?,
                "statut": row.get::<_, String>(9)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let pages = if total == 0 {
        0
    } else {
        (total + limite - 1) / limite
    };
    Ok(json!({
        "documents": documents,
        "total": total,
        "page": page,
        "pages": pages,
        "limite": limite,
    }))
}

/// Répartition des documents par dépôt, série et statut (commande `etat`
/// du script Python), avec les totaux du catalogue.
pub fn documents_etat(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    etat_dans(&chemin_catalogue(db), args)
}

fn etat_dans(catalogue: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let depot = option_texte_simple(args, "depot", 100)?;
    let conn = tools::connect(catalogue)?;
    let filtre = "WHERE (?1 IS NULL OR lower(d.depot) = lower(?1))";
    let mut statement = conn.prepare(&format!(
        "SELECT d.depot, d.serie, d.statut, count(*), min(d.debut), max(d.fin),\n\
                sum(coalesce(d.nb_vues, 0))\n\
         FROM documents d {filtre}\n\
         GROUP BY d.depot, d.serie, d.statut\n\
         ORDER BY d.depot, d.serie, d.statut"
    ))?;
    let groupes = statement
        .query_map(params![depot.clone()], |row| {
            Ok(json!({
                "depot": row.get::<_, String>(0)?,
                "serie": row.get::<_, Option<String>>(1)?,
                "statut": row.get::<_, String>(2)?,
                "documents": row.get::<_, i64>(3)?,
                "debut_min": row.get::<_, Option<String>>(4)?,
                "fin_max": row.get::<_, Option<String>>(5)?,
                "vues_declarees": row.get::<_, i64>(6)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let total_documents: i64 = conn.query_row(
        &format!("SELECT count(*) FROM documents d {filtre}"),
        params![depot.clone()],
        |row| row.get(0),
    )?;
    let total_vues: i64 = conn.query_row(
        "SELECT count(*) FROM vues v JOIN documents d ON d.cle = v.cle\n\
         WHERE (?1 IS NULL OR lower(d.depot) = lower(?1))",
        params![depot],
        |row| row.get(0),
    )?;
    Ok(json!({
        "groupes": groupes,
        "total_documents": total_documents,
        "total_vues": total_vues,
    }))
}

/// Fiche complète d'un document et ses vues paginées, avec les textes
/// intégraux enregistrés (au-delà des extraits bornés de la recherche).
pub fn document_details(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    details_dans(&chemin_catalogue(db), args)
}

fn details_dans(catalogue: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let cle = preparation::texte(args, "cle", MAX_CLE)?;
    ensure!(
        !cle.chars().any(char::is_control),
        "paramètre cle : caractères de contrôle refusés"
    );
    let limite = tools::limit_arg(args, "limite", 20)?;
    let page = page_arg(args)?;
    let offset = (page - 1).saturating_mul(limite);
    let conn = tools::connect(catalogue)?;
    let document: Option<Value> = conn
        .query_row(
            "SELECT cle, depot, serie, titre, cote, debut, fin, url,\n\
                    nb_vues, statut, note, maj\n\
             FROM documents WHERE cle = ?1",
            params![cle],
            |row| {
                Ok(json!({
                    "cle": row.get::<_, String>(0)?,
                    "depot": row.get::<_, String>(1)?,
                    "serie": row.get::<_, Option<String>>(2)?,
                    "titre": row.get::<_, String>(3)?,
                    "cote": row.get::<_, Option<String>>(4)?,
                    "debut": row.get::<_, Option<String>>(5)?,
                    "fin": row.get::<_, Option<String>>(6)?,
                    "url": row.get::<_, Option<String>>(7)?,
                    "nb_vues": row.get::<_, Option<i64>>(8)?,
                    "statut": row.get::<_, String>(9)?,
                    "note": row.get::<_, Option<String>>(10)?,
                    "maj": row.get::<_, Option<String>>(11)?,
                }))
            },
        )
        .optional()?;
    let document =
        document.with_context(|| format!("document inconnu dans le catalogue : {cle}"))?;
    let total_vues: i64 = conn.query_row(
        "SELECT count(*) FROM vues WHERE cle = ?1",
        params![cle],
        |row| row.get(0),
    )?;
    let mut statement = conn.prepare(
        "SELECT vue, url_image, fichier, sha256, texte, nature, lecteur,\n\
                source_id, maj\n\
         FROM vues WHERE cle = ?1 ORDER BY vue LIMIT ?2 OFFSET ?3",
    )?;
    let vues = statement
        .query_map(params![cle, limite, offset], |row| {
            Ok(json!({
                "vue": valeur_json(row, 0)?,
                "url_image": row.get::<_, Option<String>>(1)?,
                "fichier": row.get::<_, Option<String>>(2)?,
                "sha256": row.get::<_, Option<String>>(3)?,
                "texte": row.get::<_, Option<String>>(4)?,
                "nature": row.get::<_, Option<String>>(5)?,
                "lecteur": row.get::<_, Option<String>>(6)?,
                "source_id": row.get::<_, Option<i64>>(7)?,
                "maj": row.get::<_, Option<String>>(8)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let pages = if total_vues == 0 {
        0
    } else {
        (total_vues + limite - 1) / limite
    };
    let acces = if a_des_acces(&conn)? {
        conn.prepare(
            "SELECT type, url, fichier, note FROM document_acces\n\
             WHERE cle_document = ?1 ORDER BY cle",
        )?
        .query_map(params![cle], |row| {
            Ok(json!({
                "type": row.get::<_, String>(0)?,
                "url": row.get::<_, Option<String>>(1)?,
                "fichier": row.get::<_, Option<String>>(2)?,
                "note": row.get::<_, Option<String>>(3)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    Ok(json!({
        "document": document,
        "acces": acces,
        "vues": vues,
        "total_vues": total_vues,
        "page": page,
        "pages": pages,
        "limite": limite,
    }))
}

/// Journal local du catalogue (`journal_documents`) : qui a enregistré
/// quelle vue, avec quel résultat, à quelle date ; plus récent d'abord.
pub fn documents_journal(db: &Path, args: &Option<JsonObject>) -> Result<Value> {
    journal_dans(&chemin_catalogue(db), args)
}

fn journal_dans(catalogue: &Path, args: &Option<JsonObject>) -> Result<Value> {
    let cle = option_texte_simple(args, "cle", MAX_CLE)?;
    let agent = option_texte_simple(args, "agent", 100)?;
    let outil = option_texte_simple(args, "outil", 100)?;
    let limite = tools::limit_arg(args, "limite", 50)?;
    let page = page_arg(args)?;
    let offset = (page - 1).saturating_mul(limite);
    let conn = tools::connect(catalogue)?;
    // La table n'existe qu'après la première écriture du catalogue.
    let table_absente: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master\n\
         WHERE type = 'table' AND name = 'journal_documents'",
        [],
        |row| row.get(0),
    )?;
    if table_absente == 0 {
        return Ok(json!({
            "entrees": [],
            "total": 0,
            "page": page,
            "pages": 0,
            "limite": limite,
        }));
    }
    let filtres = "WHERE (?1 IS NULL OR j.cle = ?1)\n\
        AND (?2 IS NULL OR j.agent = ?2)\n\
        AND (?3 IS NULL OR j.outil = ?3)";
    let total: i64 = conn.query_row(
        &format!("SELECT count(*) FROM journal_documents j {filtres}"),
        params![cle.clone(), agent.clone(), outil.clone()],
        |row| row.get(0),
    )?;
    let mut statement = conn.prepare(&format!(
        "SELECT j.id, j.searched_on, j.agent, j.outil, j.cle, j.vue,\n\
                j.resultat, j.maj\n\
         FROM journal_documents j {filtres}\n\
         ORDER BY j.id DESC LIMIT ?4 OFFSET ?5"
    ))?;
    let entrees = statement
        .query_map(params![cle, agent, outil, limite, offset], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "date": row.get::<_, String>(1)?,
                "agent": row.get::<_, String>(2)?,
                "outil": row.get::<_, String>(3)?,
                "cle": row.get::<_, String>(4)?,
                "vue": valeur_json(row, 5)?,
                "resultat": row.get::<_, String>(6)?,
                "maj": row.get::<_, Option<String>>(7)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let pages = if total == 0 {
        0
    } else {
        (total + limite - 1) / limite
    };
    Ok(json!({
        "entrees": entrees,
        "total": total,
        "page": page,
        "pages": pages,
        "limite": limite,
    }))
}

// ---------------------------------------------------------------------------
// Écriture du catalogue
// ---------------------------------------------------------------------------

/// La table `document_acces` date du catalogue 0.1.0 ; une base plus ancienne
/// reste lisible, et la première archive notée la crée.
fn a_des_acces(conn: &Connection) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'document_acces'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn verifier_schema(conn: &Connection) -> Result<()> {
    let tables: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master\n\
         WHERE type = 'table' AND name IN ('documents', 'vues')",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        tables == 2,
        "ce fichier n'est pas le catalogue documents.db attendu (tables documents/vues absentes)"
    );
    let colonnes_documents: i64 = conn.query_row(
        "SELECT count(DISTINCT name) FROM pragma_table_info('documents')\n\
         WHERE name IN ('cle','depot','serie','titre','cote','debut','fin','url',\n\
                        'nb_vues','statut','note','maj')",
        [],
        |row| row.get(0),
    )?;
    let colonnes_vues: i64 = conn.query_row(
        "SELECT count(DISTINCT name) FROM pragma_table_info('vues')\n\
         WHERE name IN ('cle','vue','url_image','fichier','sha256','texte',\n\
                        'nature','lecteur','source_id','maj')",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        colonnes_documents == 12 && colonnes_vues == 10,
        "schéma du catalogue incomplet : colonnes documents/vues manquantes"
    );
    Ok(())
}

/// Vérifications avant sauvegarde, sur une ou plusieurs opérations. Les
/// lignes d'un import se voient mutuellement (overlay en mémoire), comme
/// elles se verront dans la transaction unique qui les applique.
fn verifier_operations_avant_sauvegarde(
    conn: &Connection,
    operations: &[OperationDocument],
) -> Result<()> {
    let mut presents: HashSet<String> = HashSet::new();
    let mut textes_vues: HashMap<(String, i64), bool> = HashMap::new();
    for (index, operation) in operations.iter().enumerate() {
        let suffixe = if operations.len() > 1 {
            format!(" (ligne {})", index + 1)
        } else {
            String::new()
        };
        let cle = operation.cle.as_str();
        let existe = if presents.contains(cle) {
            true
        } else {
            let existant: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM documents WHERE cle = ?1",
                    params![cle],
                    |row| row.get(0),
                )
                .optional()?;
            if existant.is_some() {
                presents.insert(cle.to_string());
            }
            existant.is_some()
        };
        if !existe {
            ensure!(
                operation.document.depot.is_some() && operation.document.titre.is_some(),
                "pour créer un document, depot et titre sont requis{suffixe}"
            );
            presents.insert(cle.to_string());
        }
        if let Some(numero) = operation.vue {
            let cle_vue = (cle.to_string(), numero);
            let texte_non_vide = match textes_vues.get(&cle_vue) {
                Some(connu) => *connu,
                None => {
                    let texte_existant: Option<String> = conn
                        .query_row(
                            "SELECT texte FROM vues WHERE cle = ?1 AND vue = ?2",
                            params![cle, numero],
                            |row| row.get(0),
                        )
                        .optional()?
                        .flatten();
                    let non_vide = texte_existant
                        .as_deref()
                        .is_some_and(|texte| !texte.trim().is_empty());
                    textes_vues.insert(cle_vue.clone(), non_vide);
                    non_vide
                }
            };
            if operation.resultat == Resultat::AucunResultat {
                ensure!(
                    !texte_non_vide,
                    "une transcription existe déjà sur cette vue ; ne pas la remplacer \
                     par un résultat négatif{suffixe}"
                );
            }
            if let Some(texte) = &operation.vue_champs.texte {
                textes_vues.insert(cle_vue, !texte.trim().is_empty());
            }
        }
    }
    Ok(())
}

fn valider_agent(agent: &str) -> Result<()> {
    ensure!(!agent.trim().is_empty(), "nom d'agent vide");
    ensure!(agent.chars().count() <= 100, "nom d'agent trop long");
    ensure!(!agent.chars().any(char::is_control), "nom d'agent invalide");
    Ok(())
}

/// Empreinte d'une image : le fichier, ou l'image `membre` d'un zip. `None`
/// pour une archive d'un autre format, que l'application n'ouvre pas.
fn empreinte(chemin: &Path, membre: Option<&str>) -> Result<Option<String>> {
    let fichier =
        File::open(chemin).with_context(|| format!("ouverture de {}", chemin.display()))?;
    let Some(membre) = membre else {
        return empreinte_flux(fichier).map(Some);
    };
    let nom = chemin.to_string_lossy().to_lowercase();
    if !(nom.ends_with(".zip") || nom.ends_with(".cbz")) {
        return Ok(None);
    }
    let mut archive = zip::ZipArchive::new(fichier)
        .with_context(|| format!("archive illisible : {}", chemin.display()))?;
    let image = archive
        .by_name(membre)
        .with_context(|| format!("image absente de l'archive : {membre}"))?;
    ensure!(image.is_file(), "{membre} est un dossier de l'archive");
    empreinte_flux(image).map(Some)
}

fn empreinte_flux(mut fichier: impl Read) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut tampon = [0_u8; 64 * 1024];
    loop {
        let lus = fichier.read(&mut tampon)?;
        if lus == 0 {
            break;
        }
        hasher.update(&tampon[..lus]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|octet| format!("{octet:02x}"))
        .collect())
}

/// Résout un fichier local sur n'importe quel disque. Les chemins relatifs
/// partent du dossier de la base principale ; les URL sont refusées en amont.
/// Retourne le chemin canonique et le chemin à stocker.
fn resoudre_chemin(db: &Path, brut: &str) -> Result<(PathBuf, String)> {
    let dossier = crate::database_folder(db)
        .canonicalize()
        .context("dossier de la base principale introuvable")?;
    let candidat = if Path::new(brut).is_absolute() {
        PathBuf::from(brut)
    } else {
        dossier.join(brut)
    };
    let reel = candidat
        .canonicalize()
        .with_context(|| format!("fichier introuvable : {brut}"))?;
    ensure!(
        reel.is_file(),
        "fichier refusé : {brut} n'est pas un fichier local"
    );
    let relatif = reel
        .strip_prefix(&dossier)
        .map(|chemin| chemin.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| chemin_lisible(&reel));
    Ok((reel, relatif))
}

/// Chemin absolu sans le préfixe `\\?\` que Windows ajoute en le résolvant.
fn chemin_lisible(chemin: &Path) -> String {
    let texte = chemin.to_string_lossy().replace('\\', "/");
    match texte.strip_prefix("//?/") {
        Some(reste) => match reste.strip_prefix("UNC/") {
            Some(partage) => format!("//{partage}"),
            None => reste.to_string(),
        },
        None => texte,
    }
}

/// Résout une image locale, seule ou dans une archive : chemin à stocker et
/// empreinte (absente si l'archive n'est pas un zip).
fn resoudre_fichier(db: &Path, brut: &str) -> Result<(String, Option<String>)> {
    let brut = verifier_syntaxe_fichier(brut)?;
    match separer_archive(&brut) {
        Some((archive, membre)) => {
            let (reel, stocke) = resoudre_chemin(db, archive)?;
            let hash = empreinte(&reel, Some(membre))?;
            Ok((format!("{stocke}{DANS_ARCHIVE}{membre}"), hash))
        }
        None => {
            let (reel, stocke) = resoudre_chemin(db, &brut)?;
            Ok((stocke, empreinte(&reel, None)?))
        }
    }
}

/// Exécute une upsert avec des noms de tables/colonnes constants dans le code.
fn upsert(
    tx: &Transaction,
    table: &str,
    cles: Vec<(&str, SqlValue)>,
    champs: Vec<(&str, SqlValue)>,
) -> Result<()> {
    let nombre_cles = cles.len();
    let mut colonnes: Vec<String> = cles.iter().map(|(nom, _)| (*nom).to_string()).collect();
    let mut valeurs: Vec<SqlValue> = cles.into_iter().map(|(_, valeur)| valeur).collect();
    let mut mises_a_jour = Vec::new();
    for (nom, valeur) in champs {
        colonnes.push(nom.to_string());
        valeurs.push(valeur);
        mises_a_jour.push(format!("{nom}=excluded.{nom}"));
    }
    let conflict = colonnes[..nombre_cles].join(", ");
    let placeholders = (1..=colonnes.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let action = if mises_a_jour.is_empty() {
        "DO NOTHING".to_string()
    } else {
        format!(
            "DO UPDATE SET {}, maj=datetime('now','localtime')",
            mises_a_jour.join(", ")
        )
    };
    let sql = format!(
        "INSERT INTO {table} ({}) VALUES ({placeholders}) ON CONFLICT ({conflict}) {action}",
        colonnes.join(", ")
    );
    tx.execute(&sql, params_from_iter(valeurs))?;
    Ok(())
}

fn upsert_document(tx: &Transaction, operation: &OperationDocument, existe: bool) -> Result<()> {
    let document = &operation.document;
    let mut champs = Vec::new();
    if let Some(valeur) = document.depot.clone() {
        champs.push(("depot", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = document.serie.clone() {
        champs.push(("serie", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = document.titre.clone() {
        champs.push(("titre", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = document.cote.clone() {
        champs.push(("cote", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = document.debut.clone() {
        champs.push(("debut", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = document.fin.clone() {
        champs.push(("fin", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = document.url.clone() {
        champs.push(("url", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = document.nb_vues {
        champs.push(("nb_vues", SqlValue::Integer(valeur)));
    }
    if let Some(valeur) = document.statut.clone() {
        champs.push(("statut", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = document.note.clone() {
        champs.push(("note", SqlValue::Text(valeur)));
    }
    if existe {
        // Un INSERT partiel violerait les colonnes NOT NULL (depot, titre)
        // avant même la résolution du conflit de cle : on met à jour
        // directement la ligne existante, comme le script Python. Les champs
        // absents ne sont pas touchés.
        ensure!(!champs.is_empty(), "aucun champ de document à enregistrer");
        let affectations = champs
            .iter()
            .map(|(nom, _)| format!("{nom}=?"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "UPDATE documents SET {affectations}, maj=datetime('now','localtime')\n\
             WHERE cle=?"
        );
        let valeurs = champs
            .into_iter()
            .map(|(_, valeur)| valeur)
            .chain(std::iter::once(SqlValue::Text(operation.cle.clone())))
            .collect::<Vec<_>>();
        tx.execute(&sql, params_from_iter(valeurs))?;
        return Ok(());
    }
    upsert(
        tx,
        "documents",
        vec![("cle", SqlValue::Text(operation.cle.clone()))],
        champs,
    )
}

/// Note l'archive locale d'un document. Une archive du même nom est la même,
/// déplacée : son chemin est mis à jour.
fn noter_archive(tx: &Transaction, cle: &str, archive: &str) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS document_acces(\n\
           cle TEXT PRIMARY KEY,\n\
           cle_document TEXT NOT NULL REFERENCES documents(cle),\n\
           type TEXT NOT NULL, url TEXT, fichier TEXT, note TEXT);",
    )?;
    let nom = archive.rsplit('/').next().unwrap_or(archive);
    tx.execute(
        "INSERT INTO document_acces (cle, cle_document, type, fichier)\n\
         VALUES (?1, ?2, 'archive', ?3)\n\
         ON CONFLICT (cle) DO UPDATE SET fichier = excluded.fichier",
        params![format!("{cle}#archive:{nom}"), cle, archive],
    )?;
    Ok(())
}

fn upsert_vue(
    tx: &Transaction,
    operation: &OperationDocument,
    numero: i64,
    lecteur: &str,
) -> Result<()> {
    let champs_vue = &operation.vue_champs;
    let mut champs = Vec::new();
    if let Some(valeur) = champs_vue.url_image.clone() {
        champs.push(("url_image", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = champs_vue.fichier.clone() {
        champs.push(("fichier", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = champs_vue.sha256.clone() {
        champs.push(("sha256", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = champs_vue.texte.clone() {
        champs.push(("texte", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = champs_vue.nature.clone() {
        champs.push(("nature", SqlValue::Text(valeur)));
    }
    if let Some(valeur) = champs_vue.source_id {
        champs.push(("source_id", SqlValue::Integer(valeur)));
    }
    champs.push(("lecteur", SqlValue::Text(lecteur.to_string())));
    if operation.resultat == Resultat::AucunResultat {
        let texte_existant: Option<String> = tx
            .query_row(
                "SELECT texte FROM vues WHERE cle = ?1 AND vue = ?2",
                params![operation.cle, numero],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        ensure!(
            texte_existant
                .as_deref()
                .is_none_or(|texte| texte.trim().is_empty()),
            "une transcription existe déjà sur cette vue ; ne pas la remplacer par un résultat négatif"
        );
    }
    // Les champs absents ne sont jamais effacés ; le résultat négatif ajoute
    // donc la trace de lecture sans remplacer une transcription existante.
    upsert(
        tx,
        "vues",
        vec![
            ("cle", SqlValue::Text(operation.cle.clone())),
            ("vue", SqlValue::Integer(numero)),
        ],
        champs,
    )
}

fn executer_transaction(
    tx: &Transaction,
    operation: &OperationDocument,
    agent: &str,
    outil: &str,
) -> Result<Value> {
    let existant: Option<(String, String)> = tx
        .query_row(
            "SELECT depot, titre FROM documents WHERE cle = ?1",
            params![operation.cle],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if existant.is_none() {
        ensure!(
            operation.document.depot.is_some() && operation.document.titre.is_some(),
            "pour créer un document, depot et titre sont requis"
        );
    }
    let nouveau_document = existant.is_none();
    if nouveau_document || !operation.document.est_vide() {
        upsert_document(tx, operation, !nouveau_document)?;
    }
    if let Some(archive) = &operation.archive {
        noter_archive(tx, &operation.cle, archive)?;
    }
    if let Some(numero) = operation.vue {
        let lecteur = operation
            .vue_champs
            .lecteur
            .clone()
            .unwrap_or_else(|| agent.to_string());
        upsert_vue(tx, operation, numero, &lecteur)?;
    }
    let resultat = if operation.vue.is_none() {
        "document"
    } else {
        operation.resultat.nom()
    };
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS journal_documents(\n\
           id INTEGER PRIMARY KEY, searched_on TEXT NOT NULL, agent TEXT NOT NULL,\n\
           outil TEXT NOT NULL, cle TEXT NOT NULL, vue INTEGER, resultat TEXT NOT NULL,\n\
           maj TEXT NOT NULL DEFAULT (datetime('now','localtime')));",
    )?;
    tx.execute(
        "INSERT INTO journal_documents\n\
         (searched_on, agent, outil, cle, vue, resultat) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            services::today_iso(),
            agent,
            outil,
            operation.cle,
            operation.vue,
            resultat
        ],
    )?;
    let journal_id = tx.last_insert_rowid();
    Ok(json!({
        "cle": operation.cle,
        "vue": operation.vue,
        "nouveau_document": nouveau_document,
        "resultat": resultat,
        "journal_id": journal_id,
    }))
}

/// Exécute après approbation : verrou et copie du catalogue, puis une unique
/// transaction pour les tables du catalogue et son journal local.
pub fn executer(db: &Path, agent: &str, operation: &OperationCatalogue) -> Result<Value> {
    let catalogue = chemin_catalogue(db);
    ensure!(
        !meme_fichier(db, &catalogue),
        "le catalogue doit rester séparé de la base principale"
    );
    match operation {
        OperationCatalogue::Enregistrer(operation) => {
            executer_sur(db, &catalogue, agent, operation)
        }
        OperationCatalogue::Importer(import) => executer_import_sur(db, &catalogue, agent, import),
    }
}

/// Résout le fichier local d'une opération (chemin stocké relatif et
/// empreinte sha256) avant toute ouverture en écriture.
fn resoudre_fichier_operation(db: &Path, operation: &mut OperationDocument) -> Result<()> {
    if let Some(fichier) = operation.vue_champs.fichier.clone() {
        let (stocke, hash) = resoudre_fichier(db, &fichier)?;
        if let (Some(attendue), Some(hash)) = (&operation.vue_champs.sha256, &hash) {
            ensure!(
                attendue == hash,
                "sha256 ne correspond pas au fichier local"
            );
        }
        operation.vue_champs.fichier = Some(stocke);
        operation.vue_champs.sha256 = hash.or(operation.vue_champs.sha256.take());
    }
    if let Some(archive) = operation.archive.take() {
        operation.archive = Some(resoudre_chemin(db, &archive)?.1);
    }
    Ok(())
}

/// Ajoute les chemins de la copie de sauvegarde et du catalogue au résultat.
fn annoter_resultat(resultat: &mut Value, sauvegarde: &Path, catalogue: &Path) {
    if let Value::Object(objet) = resultat {
        objet.insert(
            "sauvegarde".into(),
            Value::String(sauvegarde.display().to_string()),
        );
        objet.insert(
            "catalogue".into(),
            Value::String(catalogue.display().to_string()),
        );
    }
}

/// Variante testable avec un chemin de catalogue explicite.
pub(crate) fn executer_sur(
    db: &Path,
    catalogue: &Path,
    agent: &str,
    operation: &OperationDocument,
) -> Result<Value> {
    ensure!(
        catalogue.is_file(),
        "catalogue introuvable : {}",
        catalogue.display()
    );
    ensure!(
        !meme_fichier(db, catalogue),
        "le catalogue doit rester séparé de la base principale"
    );
    let agent = agent.trim();
    valider_agent(agent)?;
    let _verrou = Verrou::prendre(catalogue)?;
    let mut operation = operation.clone();
    {
        let conn = tools::connect(catalogue)?;
        verifier_schema(&conn)?;
        verifier_operations_avant_sauvegarde(&conn, std::slice::from_ref(&operation))?;
    }
    resoudre_fichier_operation(db, &mut operation)?;
    let sauvegarde =
        ecriture::sauvegarde_avec(catalogue, "enregistrer_document", |source, destination| {
            services::backup_sqlite(source, destination).map(|_| ())
        })?;
    let mut conn = Connection::open(catalogue)
        .with_context(|| format!("ouverture en écriture de {}", catalogue.display()))?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    let tx = conn.transaction()?;
    let mut resultat = executer_transaction(&tx, &operation, agent, "enregistrer_document")?;
    tx.commit()
        .context("validation de la transaction du catalogue")?;
    annoter_resultat(&mut resultat, &sauvegarde, catalogue);
    Ok(resultat)
}

/// Import par lot après approbation : verrou et copie du catalogue, puis une
/// unique transaction atomique pour toutes les lignes et le journal local.
/// Toute ligne en échec annule l'intégralité de l'import.
pub(crate) fn executer_import_sur(
    db: &Path,
    catalogue: &Path,
    agent: &str,
    import: &OperationImport,
) -> Result<Value> {
    ensure!(
        catalogue.is_file(),
        "catalogue introuvable : {}",
        catalogue.display()
    );
    ensure!(
        !meme_fichier(db, catalogue),
        "le catalogue doit rester séparé de la base principale"
    );
    let agent = agent.trim();
    valider_agent(agent)?;
    let _verrou = Verrou::prendre(catalogue)?;
    let mut operations = import.operations.clone();
    {
        let conn = tools::connect(catalogue)?;
        verifier_schema(&conn)?;
        verifier_operations_avant_sauvegarde(&conn, &operations)?;
    }
    for operation in &mut operations {
        resoudre_fichier_operation(db, operation)?;
    }
    let sauvegarde =
        ecriture::sauvegarde_avec(catalogue, "importer_documents", |source, destination| {
            services::backup_sqlite(source, destination).map(|_| ())
        })?;
    let mut conn = Connection::open(catalogue)
        .with_context(|| format!("ouverture en écriture de {}", catalogue.display()))?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    let tx = conn.transaction()?;
    let mut resultats = Vec::with_capacity(operations.len());
    let mut nouveaux_documents = 0_i64;
    for operation in &operations {
        let resultat = executer_transaction(&tx, operation, agent, "importer_documents")?;
        if resultat["nouveau_document"].as_bool() == Some(true) {
            nouveaux_documents += 1;
        }
        resultats.push(resultat);
    }
    tx.commit()
        .context("validation de la transaction du catalogue")?;
    let mut resultat = json!({
        "lignes": operations.len(),
        "nouveaux_documents": nouveaux_documents,
        "resultats": resultats,
    });
    annoter_resultat(&mut resultat, &sauvegarde, catalogue);
    Ok(resultat)
}

// ---------------------------------------------------------------------------
// Déclarations MCP
// ---------------------------------------------------------------------------

fn schema_limite() -> Value {
    json!({ "type": "integer", "minimum": 1, "maximum": tools::MAX_LIMIT })
}

pub fn definitions() -> Vec<Tool> {
    let texte = |max: usize| json!({ "type": "string", "maxLength": max });
    let entier = || json!({ "type": "integer", "minimum": 1 });
    vec![
        Tool::new(
            "chercher_documents",
            "Catalogue documents.db en lecture seule : recherche plain texte dans les titres, cotes, identifiants ark, noms d'archive et d'image et textes déjà enregistrés (vues.texte), sans lancer d'OCR, sans accents ni majuscules. Retourne des extraits bornés et une pagination. Un indice OCR ou index est une piste, pas une preuve : relire l'acte avant de conclure.",
            schema(
                json!({
                    "texte": texte(tools::MAX_TEXT),
                    "limite": schema_limite(),
                    "page": { "type": "integer", "minimum": 1 }
                }),
                &["texte"],
            ),
        ),
        Tool::new(
            "documents_a_lire",
            "Catalogue documents.db en lecture seule : liste les documents a_lire ou partiel, avec filtres facultatifs depot, serie et annee, et pagination.",
            schema(
                json!({
                    "depot": texte(100),
                    "serie": texte(300),
                    "annee": { "type": "integer", "minimum": 1, "maximum": 9999 },
                    "limite": schema_limite(),
                    "page": { "type": "integer", "minimum": 1 }
                }),
                &[],
            ),
        ),
        Tool::new(
            "enregistrer_document",
            "ÉCRITURE dans documents.db séparé, avec droit d'agent, verrou, copie horaire et journal local. Sans vue : met à jour les métadonnées d'un document (champs absents inchangés). Avec vue : enregistre une page lue, son texte/nature, son image locale (chemin absolu ou relatif à la base, sur tout disque ; image dans une archive : « F:/registre.zip!/image.jpg », vérifiée si zip, seulement notée si 7z, rar ou tar) ou sa liaison source_id ; images sans numéro : vue = leur rang, le nom reste dans fichier. archive = archive locale du document entier, même sans page lue ; les URL vont dans url/url_image et ne sont pas téléchargées. resultat=aucun_resultat consigne seulement la page et le lecteur, sans image, texte ou liaison. Pour créer un document, depot et titre sont requis. Ne déduit ni statut global ni niveau de preuve A/B/C.",
            schema(
                json!({
                    "cle": texte(MAX_CLE),
                    "vue": entier(),
                    "depot": texte(100), "serie": texte(300), "titre": texte(500),
                    "cote": texte(500), "debut": texte(100), "fin": texte(100),
                    "url": texte(MAX_URL), "nb_vues": { "type": "integer", "minimum": 0 },
                    "statut": { "type": "string", "enum": ["a_lire", "partiel", "lu", "inaccessible"] },
                    "note": texte(MAX_NOTE), "archive": texte(MAX_CHEMIN),
                    "url_image": texte(MAX_URL), "fichier": texte(MAX_CHEMIN),
                    "sha256": texte(64), "texte": texte(MAX_TEXTE),
                    "nature": { "type": "string", "enum": ["transcription", "index", "resume", "ocr"] },
                    "lecteur": texte(200), "source_id": entier(),
                    "resultat": { "type": "string", "enum": ["trouve", "aucun_resultat"] }
                }),
                &["cle"],
            ),
        ),
        Tool::new(
            "documents_etat",
            "Catalogue documents.db en lecture seule : répartition des documents par dépôt, série et statut (commande etat du script Python), avec les totaux du catalogue. Filtre depot facultatif.",
            schema(json!({ "depot": texte(100) }), &[]),
        ),
        Tool::new(
            "document_details",
            "Catalogue documents.db en lecture seule : fiche complète d'un document (toutes métadonnées et note), ses accès (archive locale) et ses vues paginées avec les textes intégraux déjà enregistrés, au-delà des extraits bornés de chercher_documents. Un indice OCR ou index reste une piste : relire l'acte avant de conclure.",
            schema(
                json!({
                    "cle": texte(MAX_CLE),
                    "limite": schema_limite(),
                    "page": { "type": "integer", "minimum": 1 }
                }),
                &["cle"],
            ),
        ),
        Tool::new(
            "documents_journal",
            "Catalogue documents.db en lecture seule : journal local journal_documents (agent, outil, cle, vue, résultat, date de chaque écriture du catalogue), filtrable par cle, agent et outil, plus récent d'abord, avec pagination.",
            schema(
                json!({
                    "cle": texte(MAX_CLE),
                    "agent": texte(100),
                    "outil": texte(100),
                    "limite": schema_limite(),
                    "page": { "type": "integer", "minimum": 1 }
                }),
                &[],
            ),
        ),
        Tool::new(
            "importer_documents",
            "ÉCRITURE par lot dans documents.db séparé, avec droit d'agent, verrou, copie horaire et journal local (outil=importer_documents). Le paramètre lignes est un tableau de 1 à 200 objets, chaque ligne validée comme un appel enregistrer_document : document sans vue (depot et titre requis à la création), ou vue avec texte/nature/fichier/url_image/source_id/resultat. Une unique transaction atomique : toute ligne invalide annule tout l'import. Les champs absents ne sont jamais effacés ; les fichiers locaux sont résolus et empreintés (sha256) comme dans enregistrer_document. Ne déduit ni statut global ni niveau de preuve A/B/C.",
            schema(
                json!({
                    "lignes": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_LIGNES_IMPORT,
                        "items": { "type": "object" }
                    }
                }),
                &["lignes"],
            ),
        ),
    ]
}

#[cfg(test)]
#[path = "documents_tests.rs"]
mod tests;
