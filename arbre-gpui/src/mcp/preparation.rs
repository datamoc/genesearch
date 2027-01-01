//! Préparation des outils MCP d'écriture (phase 2) : validation pure des
//! paramètres (aucun effet de bord) et structures d'opérations prêtes à
//! être exécutées après approbation UI. Voir `ecriture.rs` pour l'exécution.

use anyhow::{Context, Result, bail};
use rmcp::model::JsonObject;
use serde_json::Value;

const MAX_LISTE: usize = 50;

// ---------------------------------------------------------------------------
// Validation des paramètres (pure, sans effet de bord)
// ---------------------------------------------------------------------------

pub(crate) fn texte(args: &Option<JsonObject>, cle: &str, max: usize) -> Result<String> {
    let brut = args
        .as_ref()
        .and_then(|a| a.get(cle))
        .and_then(Value::as_str)
        .with_context(|| format!("paramètre texte requis : {cle}"))?;
    let texte = brut.trim();
    if texte.is_empty() {
        bail!("paramètre {cle} vide");
    }
    if texte.chars().count() > max {
        bail!("paramètre {cle} trop long (max {max} caractères)");
    }
    Ok(texte.to_string())
}

pub(crate) fn texte_optionnel(
    args: &Option<JsonObject>,
    cle: &str,
    max: usize,
) -> Result<Option<String>> {
    match args.as_ref().and_then(|a| a.get(cle)) {
        None => Ok(None),
        Some(Value::Null) => Ok(None),
        Some(_) => Ok(Some(texte(args, cle, max)?)),
    }
}

pub(crate) fn entier(args: &Option<JsonObject>, cle: &str) -> Result<i64> {
    let valeur = args
        .as_ref()
        .and_then(|a| a.get(cle))
        .and_then(Value::as_i64)
        .with_context(|| format!("paramètre entier requis : {cle}"))?;
    if valeur <= 0 {
        bail!("paramètre {cle} doit être positif");
    }
    Ok(valeur)
}

pub(crate) fn entier_optionnel(args: &Option<JsonObject>, cle: &str) -> Result<Option<i64>> {
    match args.as_ref().and_then(|a| a.get(cle)) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => Ok(Some(entier(args, cle)?)),
    }
}

fn liste_entiers(args: &Option<JsonObject>, cle: &str) -> Result<Vec<i64>> {
    let Some(valeur) = args.as_ref().and_then(|a| a.get(cle)) else {
        return Ok(Vec::new());
    };
    let tableau = valeur
        .as_array()
        .with_context(|| format!("paramètre {cle} doit être une liste d'entiers"))?;
    if tableau.len() > MAX_LISTE {
        bail!("paramètre {cle} : max {MAX_LISTE} éléments");
    }
    let mut ids = Vec::with_capacity(tableau.len());
    for element in tableau {
        let id = element
            .as_i64()
            .with_context(|| format!("paramètre {cle} : entier requis"))?;
        if id <= 0 {
            bail!("paramètre {cle} : identifiants positifs requis");
        }
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

pub(crate) fn tronque(texte: &str, max: usize) -> String {
    if texte.chars().count() <= max {
        texte.to_string()
    } else {
        format!("{}…", texte.chars().take(max).collect::<String>())
    }
}

// ---------------------------------------------------------------------------
// Opérations préparées
// ---------------------------------------------------------------------------

pub struct SourcePreparee {
    pub label: String,
    pub reference: Option<String>,
    pub url: Option<String>,
}

pub struct LecturePreparee {
    pub source_id: Option<i64>,
    pub nouvelle_source: Option<SourcePreparee>,
    pub locator_valeur: String,
    pub transcription: Option<String>,
    pub observation: Option<String>,
    pub personnes: Vec<i64>,
    pub evenements: Vec<i64>,
}

pub struct AffirmationPreparee {
    pub sujet_type: String,
    pub sujet_id: i64,
    pub proposition: String,
    pub certitude: String,
    pub notes: Option<String>,
    pub lecture_id: Option<i64>,
}

pub struct EntreeJournal {
    pub requete: String,
    pub resultat: String,
    pub prochaine_etape: Option<String>,
}

pub enum Operation {
    Lecture(LecturePreparee),
    Affirmation(AffirmationPreparee),
    Journal(EntreeJournal),
}

impl Operation {
    pub fn outil(&self) -> &'static str {
        match self {
            Operation::Lecture(_) => "enregistrer_lecture",
            Operation::Affirmation(_) => "ajouter_affirmation",
            Operation::Journal(_) => "journaliser_recherche",
        }
    }

    /// Résumé lisible affiché dans la modale d'approbation de l'UI.
    pub fn resume(&self) -> String {
        match self {
            Operation::Lecture(lecture) => {
                let source = match (&lecture.source_id, &lecture.nouvelle_source) {
                    (Some(id), None) => format!("source existante #{id}"),
                    (None, Some(nouvelle)) => {
                        format!("nouvelle source « {} »", tronque(&nouvelle.label, 120))
                    }
                    _ => "source indéterminée".into(),
                };
                format!(
                    "Lecture « {} » ({}) — transcription : {}, observation : {}, {} personne(s), {} événement(s) lié(s)",
                    tronque(&lecture.locator_valeur, 80),
                    source,
                    lecture.transcription.is_some(),
                    lecture.observation.is_some(),
                    lecture.personnes.len(),
                    lecture.evenements.len(),
                )
            }
            Operation::Affirmation(affirmation) => format!(
                "Affirmation {} sur {} #{} : « {} »{}",
                affirmation.certitude,
                affirmation.sujet_type,
                affirmation.sujet_id,
                tronque(&affirmation.proposition, 200),
                match affirmation.lecture_id {
                    Some(id) => format!(" (lecture #{id} liée)"),
                    None => String::new(),
                },
            ),
            Operation::Journal(entree) => format!(
                "Entrée research_log : « {} » → « {} »",
                tronque(&entree.requete, 150),
                tronque(&entree.resultat, 150),
            ),
        }
    }
}

/// Valide les paramètres d'un outil d'écriture et prépare l'opération.
/// Aucun effet de bord : peut être appelé avant l'approbation UI.
pub fn preparer(nom: &str, args: &Option<JsonObject>) -> Result<Operation> {
    match nom {
        "enregistrer_lecture" => {
            let source_id = entier_optionnel(args, "source_id")?;
            let nouvelle_source = match args.as_ref().and_then(|a| a.get("nouvelle_source")) {
                None | Some(Value::Null) => None,
                Some(Value::Object(_)) => Some(SourcePreparee {
                    label: texte_dans_objet(args, "nouvelle_source", "label", 500)?,
                    reference: texte_dans_objet_optionnel(
                        args,
                        "nouvelle_source",
                        "reference",
                        500,
                    )?,
                    url: texte_dans_objet_optionnel(args, "nouvelle_source", "url", 500)?,
                }),
                Some(_) => bail!("nouvelle_source doit être un objet"),
            };
            if source_id.is_some() == nouvelle_source.is_some() {
                bail!("fournir exactement l'un de source_id ou nouvelle_source");
            }
            Ok(Operation::Lecture(LecturePreparee {
                source_id,
                nouvelle_source,
                locator_valeur: texte(args, "vue", 100)?,
                transcription: texte_optionnel(args, "transcription", 4000)?,
                observation: texte_optionnel(args, "observation", 4000)?,
                personnes: liste_entiers(args, "personnes")?,
                evenements: liste_entiers(args, "evenements")?,
            }))
        }
        "ajouter_affirmation" => {
            let sujet_type = texte(args, "sujet_type", 20)?;
            if !matches!(sujet_type.as_str(), "person" | "event" | "relation") {
                bail!("sujet_type doit valoir person, event ou relation");
            }
            let certitude = texte(args, "certitude", 1)?;
            if !matches!(certitude.as_str(), "A" | "B" | "C") {
                bail!("certitude doit valoir A, B ou C");
            }
            let lecture_id = entier_optionnel(args, "lecture_id")?;
            if certitude == "A" && lecture_id.is_none() {
                bail!("la certitude A (acte lu) exige une lecture liée (lecture_id)");
            }
            Ok(Operation::Affirmation(AffirmationPreparee {
                sujet_type,
                sujet_id: entier(args, "sujet_id")?,
                proposition: texte(args, "proposition", 1000)?,
                certitude,
                notes: texte_optionnel(args, "notes", 2000)?,
                lecture_id,
            }))
        }
        "journaliser_recherche" => Ok(Operation::Journal(EntreeJournal {
            requete: texte(args, "requete", 500)?,
            resultat: texte(args, "resultat", 2000)?,
            prochaine_etape: texte_optionnel(args, "prochaine_etape", 500)?,
        })),
        autre => bail!("outil d'écriture inconnu : {autre}"),
    }
}

/// Lit un texte dans un sous-objet (`nouvelle_source.label`, etc.).
fn texte_dans_objet(
    args: &Option<JsonObject>,
    objet: &str,
    cle: &str,
    max: usize,
) -> Result<String> {
    let brut = args
        .as_ref()
        .and_then(|a| a.get(objet))
        .and_then(Value::as_object)
        .and_then(|o| o.get(cle))
        .and_then(Value::as_str)
        .with_context(|| format!("paramètre texte requis : {objet}.{cle}"))?;
    let texte = brut.trim();
    if texte.is_empty() || texte.chars().count() > max {
        bail!("paramètre {objet}.{cle} vide ou trop long (max {max})");
    }
    Ok(texte.to_string())
}

fn texte_dans_objet_optionnel(
    args: &Option<JsonObject>,
    objet: &str,
    cle: &str,
    max: usize,
) -> Result<Option<String>> {
    let present = args
        .as_ref()
        .and_then(|a| a.get(objet))
        .and_then(Value::as_object)
        .and_then(|o| o.get(cle))
        .map(|v| !v.is_null())
        .unwrap_or(false);
    if present {
        Ok(Some(texte_dans_objet(args, objet, cle, max)?))
    } else {
        Ok(None)
    }
}
