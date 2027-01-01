//! Outils MCP de parcours du graphe généalogique (lecture seule).
//!
//! Le graphe est chargé en mémoire à chaque appel (quelques milliers de
//! personnes : quelques millisecondes). Une relation `parent` va de
//! `person_a` (le parent) vers `person_b` (l'enfant) ; `époux` est symétrique.
//! Chaque lien porte un niveau de preuve : la meilleure certitude (A, B, C)
//! des lignes `evidence` rattachées à la relation et des affirmations
//! portant sur elle, si elles sont `supported` ou si, proposées par un agent,
//! elles s'appuient sur une lecture enregistrée. Une **chaîne** est aussi solide que son
//! maillon le plus faible : elle est « prouvée » quand tous ses liens sont A.

use std::collections::{HashMap, HashSet, VecDeque};

use anyhow::{Context, Result, bail};
use rmcp::model::JsonObject;
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::mcp::tools::{connect, id_arg, limit_arg};
use crate::model::is_birth_kind;

const NIVEAU_A: u8 = 3;
const MAX_NOEUDS: i64 = 500;
const MAX_GENERATIONS: i64 = 40;
const MOTS_CLES_NOBLESSE: [&str; 14] = [
    "seigneur",
    "baron",
    "chevalier",
    "écuyer",
    "comte",
    "marquis",
    "vicomte",
    "duc de",
    "noble",
    "damoiseau",
    "gentilhomme",
    "comtesse",
    "duchesse",
    "dame de",
];

fn rang(certitude: &str) -> u8 {
    match certitude {
        "A" => 3,
        "B" => 2,
        "C" => 1,
        _ => 0,
    }
}

pub(crate) fn lettre(niveau: u8) -> Value {
    match niveau {
        3 => json!("A"),
        2 => json!("B"),
        1 => json!("C"),
        _ => Value::Null,
    }
}

/// Graphe de filiation et d'union avec niveau de preuve par relation.
#[derive(Default)]
pub(crate) struct Graphe {
    noms: HashMap<i64, String>,
    /// enfant -> [(parent, relation)]
    parents: HashMap<i64, Vec<(i64, i64)>>,
    /// parent -> [(enfant, relation)]
    enfants: HashMap<i64, Vec<(i64, i64)>>,
    /// personne -> [(conjoint, relation)]
    conjoints: HashMap<i64, Vec<(i64, i64)>>,
    niveaux: HashMap<i64, u8>,
}

impl Graphe {
    pub(crate) fn charger(conn: &Connection) -> Result<Self> {
        let mut g = Graphe::default();
        let mut personnes = conn.prepare("SELECT id, full_name FROM persons")?;
        for ligne in
            personnes.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        {
            let (id, nom) = ligne?;
            g.noms.insert(id, nom);
        }
        let mut relations = conn.prepare("SELECT id, person_a, person_b, kind FROM relations")?;
        let lignes = relations.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        for ligne in lignes {
            let (id, a, b, kind) = ligne?;
            match kind.as_str() {
                "parent" => {
                    g.enfants.entry(a).or_default().push((b, id));
                    g.parents.entry(b).or_default().push((a, id));
                }
                "époux" => {
                    g.conjoints.entry(a).or_default().push((b, id));
                    g.conjoints.entry(b).or_default().push((a, id));
                }
                _ => {}
            }
        }
        let mut preuves = conn
            .prepare("SELECT relation_id, certainty FROM evidence WHERE relation_id IS NOT NULL")?;
        let mut affirmations = conn.prepare(
            "SELECT subject_id, certainty FROM claims
             WHERE subject_type = 'relation' AND certainty IS NOT NULL
               AND (status = 'supported' OR (status = 'proposed' AND EXISTS (
                     SELECT 1 FROM claim_readings l
                     WHERE l.claim_id = claims.id AND l.stance = 'supports')))",
        )?;
        for requete in [&mut preuves, &mut affirmations] {
            let lignes = requete.query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
            })?;
            for ligne in lignes {
                let (relation, certitude) = ligne?;
                let niveau = rang(certitude.as_deref().unwrap_or(""));
                let entree = g.niveaux.entry(relation).or_insert(0);
                *entree = (*entree).max(niveau);
            }
        }
        Ok(g)
    }

    pub(crate) fn existe(&self, id: i64) -> bool {
        self.noms.contains_key(&id)
    }

    fn nom(&self, id: i64) -> &str {
        self.noms.get(&id).map(String::as_str).unwrap_or("?")
    }

    pub(crate) fn niveau(&self, relation: i64) -> u8 {
        self.niveaux.get(&relation).copied().unwrap_or(0)
    }

    fn voisins(&self, id: i64, vers_les_parents: bool) -> &[(i64, i64)] {
        let table = if vers_les_parents {
            &self.parents
        } else {
            &self.enfants
        };
        table.get(&id).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Ancêtres (racines comprises) atteignables par des liens de niveau
    /// au moins `seuil`, en ignorant éventuellement une relation.
    pub(crate) fn ancetres(&self, racines: &[i64], seuil: u8, exclue: Option<i64>) -> HashSet<i64> {
        let mut vus: HashSet<i64> = racines.iter().copied().collect();
        let mut pile: Vec<i64> = racines.to_vec();
        while let Some(x) = pile.pop() {
            for &(p, r) in self.voisins(x, true) {
                if Some(r) != exclue && self.niveau(r) >= seuil && vus.insert(p) {
                    pile.push(p);
                }
            }
        }
        vus
    }

    fn lien_json(&self, id: i64, relation: i64) -> Value {
        json!({ "id": id, "nom": self.nom(id), "relation_id": relation,
                "certitude_lien": lettre(self.niveau(relation)) })
    }

    /// Parcours en largeur (ascendant ou descendant) avec, pour chaque
    /// personne, la génération la plus proche et la meilleure chaîne de preuve.
    fn parcourir(&self, depart: i64, vers_les_parents: bool, max_gen: usize) -> Vec<Noeud> {
        let mut noeuds: HashMap<i64, Noeud> = HashMap::new();
        let mut ordre = vec![depart];
        noeuds.insert(
            depart,
            Noeud {
                id: depart,
                generation: 0,
                via: None,
                chaine: NIVEAU_A,
            },
        );
        let mut file = VecDeque::from([depart]);
        while let Some(x) = file.pop_front() {
            let generation = noeuds[&x].generation;
            if generation >= max_gen {
                continue;
            }
            for &(y, r) in self.voisins(x, vers_les_parents) {
                if let std::collections::hash_map::Entry::Vacant(e) = noeuds.entry(y) {
                    e.insert(Noeud {
                        id: y,
                        generation: generation + 1,
                        via: Some((x, r)),
                        chaine: 0,
                    });
                    ordre.push(y);
                    file.push_back(y);
                }
            }
        }
        // Meilleure chaîne (maillon le plus faible maximal) par relaxation.
        let mut a_traiter = VecDeque::from([depart]);
        let mut chaines: HashMap<i64, u8> = HashMap::from([(depart, NIVEAU_A)]);
        while let Some(x) = a_traiter.pop_front() {
            let base = chaines[&x];
            for &(y, r) in self.voisins(x, vers_les_parents) {
                if !noeuds.contains_key(&y) {
                    continue;
                }
                let candidat = base.min(self.niveau(r));
                if chaines.get(&y).is_none_or(|&actuel| candidat > actuel) {
                    chaines.insert(y, candidat);
                    a_traiter.push_back(y);
                }
            }
        }
        ordre
            .into_iter()
            .map(|id| {
                let mut noeud = noeuds.remove(&id).unwrap_or_default();
                noeud.chaine = chaines.get(&id).copied().unwrap_or(0);
                noeud
            })
            .collect()
    }

    fn noeud_json(&self, n: &Noeud) -> Value {
        let (depuis, relation) = n
            .via
            .map_or((Value::Null, Value::Null), |(d, r)| (json!(d), json!(r)));
        json!({
            "id": n.id, "nom": self.nom(n.id), "generation": n.generation,
            "depuis_id": depuis, "relation_id": relation,
            "certitude_lien": n.via.map_or(Value::Null, |(_, r)| lettre(self.niveau(r))),
            "certitude_chaine": lettre(n.chaine), "chaine_prouvee": n.chaine == NIVEAU_A,
        })
    }
}

#[derive(Default)]
struct Noeud {
    id: i64,
    generation: usize,
    via: Option<(i64, i64)>,
    chaine: u8,
}

fn entier_borne(args: &Option<JsonObject>, cle: &str, defaut: i64, max: i64) -> Result<i64> {
    match args.as_ref().and_then(|a| a.get(cle)) {
        None | Some(Value::Null) => Ok(defaut),
        Some(v) => Ok(v
            .as_i64()
            .with_context(|| format!("paramètre {cle} entier requis"))?
            .clamp(1, max)),
    }
}

fn charger_personne(
    db: &std::path::Path,
    args: &Option<JsonObject>,
    cle: &str,
) -> Result<(Graphe, i64)> {
    let id = id_arg(args, cle)?;
    let graphe = Graphe::charger(&connect(db)?)?;
    if !graphe.existe(id) {
        bail!("personne introuvable : #{id}");
    }
    Ok((graphe, id))
}

/// Parents, conjoints, enfants et fratrie d'une personne, avec niveau de preuve des liens.
pub fn get_family(db: &std::path::Path, args: &Option<JsonObject>) -> Result<Value> {
    let (g, id) = charger_personne(db, args, "id")?;
    let liste = |liens: &[(i64, i64)]| -> Vec<Value> {
        liens.iter().map(|&(p, r)| g.lien_json(p, r)).collect()
    };
    let mut fratrie: Vec<Value> = Vec::new();
    let mut vus = HashSet::from([id]);
    for &(parent, _) in g.voisins(id, true) {
        for &(frere, relation) in g.voisins(parent, false) {
            if vus.insert(frere) {
                let mut fiche = g.lien_json(frere, relation);
                fiche["parent_commun_id"] = json!(parent);
                fratrie.push(fiche);
            }
        }
    }
    let conjoints = g.conjoints.get(&id).map(Vec::as_slice).unwrap_or(&[]);
    Ok(json!({
        "personne": { "id": id, "nom": g.nom(id) },
        "parents": liste(g.voisins(id, true)),
        "conjoints": liste(conjoints),
        "enfants": liste(g.voisins(id, false)),
        "fratrie": fratrie,
    }))
}

fn parcours(
    db: &std::path::Path,
    args: &Option<JsonObject>,
    vers_les_parents: bool,
) -> Result<Value> {
    let (g, id) = charger_personne(db, args, "id")?;
    let generations = entier_borne(args, "generations", 5, MAX_GENERATIONS)? as usize;
    let limite = entier_borne(args, "limite", 200, MAX_NOEUDS)? as usize;
    let mut noeuds = g.parcourir(id, vers_les_parents, generations);
    noeuds.remove(0);
    let total = noeuds.len();
    let prouves = noeuds.iter().filter(|n| n.chaine == NIVEAU_A).count();
    Ok(json!({
        "depart": { "id": id, "nom": g.nom(id) },
        "total": total, "chaine_prouvee_A": prouves, "tronque": total > limite,
        "personnes": noeuds.iter().take(limite).map(|n| g.noeud_json(n)).collect::<Vec<_>>(),
    }))
}

/// Ascendants jusqu'à N générations avec la chaîne de preuve depuis le départ.
pub fn get_ancestors(db: &std::path::Path, args: &Option<JsonObject>) -> Result<Value> {
    parcours(db, args, true)
}

/// Descendants jusqu'à N générations avec la chaîne de preuve depuis le départ.
pub fn get_descendants(db: &std::path::Path, args: &Option<JsonObject>) -> Result<Value> {
    parcours(db, args, false)
}

/// Plus court chemin de parenté (parents, enfants, conjoints) entre deux personnes.
pub fn find_relationship_path(db: &std::path::Path, args: &Option<JsonObject>) -> Result<Value> {
    let (g, de) = charger_personne(db, args, "de")?;
    let vers = id_arg(args, "vers")?;
    if !g.existe(vers) {
        bail!("personne introuvable : #{vers}");
    }
    let profondeur = entier_borne(args, "profondeur_max", 40, 100)? as usize;
    let mut precedent: HashMap<i64, (i64, &'static str, i64)> = HashMap::new();
    let mut profondeurs: HashMap<i64, usize> = HashMap::from([(de, 0)]);
    let mut file = VecDeque::from([de]);
    while let Some(x) = file.pop_front() {
        if x == vers {
            break;
        }
        let niveau = profondeurs[&x];
        if niveau >= profondeur {
            continue;
        }
        let voisins = g
            .voisins(x, true)
            .iter()
            .map(|&(y, r)| (y, "parent", r))
            .chain(g.voisins(x, false).iter().map(|&(y, r)| (y, "enfant", r)))
            .chain(
                g.conjoints
                    .get(&x)
                    .into_iter()
                    .flatten()
                    .map(|&(y, r)| (y, "conjoint", r)),
            );
        for (y, etape, relation) in voisins {
            if let std::collections::hash_map::Entry::Vacant(e) = profondeurs.entry(y) {
                e.insert(niveau + 1);
                precedent.insert(y, (x, etape, relation));
                file.push_back(y);
            }
        }
    }
    if !profondeurs.contains_key(&vers) {
        return Ok(
            json!({ "trouve": false, "de": de, "vers": vers, "profondeur_max": profondeur }),
        );
    }
    let mut chemin = vec![json!({ "id": vers, "nom": g.nom(vers), "etape": Value::Null })];
    let mut faible = NIVEAU_A;
    let mut courant = vers;
    while courant != de {
        let (avant, etape, relation) = precedent[&courant];
        faible = faible.min(g.niveau(relation));
        let dernier = chemin.last_mut().expect("chemin non vide");
        dernier["etape"] = json!(format!("{etape} de la personne précédente"));
        dernier["relation_id"] = json!(relation);
        dernier["certitude_lien"] = lettre(g.niveau(relation));
        chemin.push(json!({ "id": avant, "nom": g.nom(avant) }));
        courant = avant;
    }
    chemin.reverse();
    Ok(json!({
        "trouve": true, "longueur": chemin.len() - 1,
        "certitude_chaine": lettre(faible), "chemin": chemin,
    }))
}

/// Pour chaque mot-clé : premier extrait trouvé dans les notes et détails d'événements.
fn extraits(conn: &Connection, mots: &[String]) -> Result<HashMap<i64, String>> {
    let mut trouves: HashMap<i64, String> = HashMap::new();
    let mut ajoute = |id: i64, texte: String| {
        let bas = texte.to_lowercase();
        if mots.iter().any(|m| bas.contains(m.as_str())) {
            trouves
                .entry(id)
                .or_insert_with(|| texte.chars().take(80).collect());
        }
    };
    let mut events =
        conn.prepare("SELECT person_id, details FROM events WHERE details IS NOT NULL")?;
    for l in events.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
        let (id, texte) = l?;
        ajoute(id, texte);
    }
    let mut notes = conn.prepare("SELECT id, notes FROM persons WHERE notes IS NOT NULL")?;
    for l in notes.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
        let (id, texte) = l?;
        ajoute(id, texte);
    }
    Ok(trouves)
}

fn liste_ids(args: &Option<JsonObject>, cle: &str) -> Result<Vec<i64>> {
    match args.as_ref().and_then(|a| a.get(cle)) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(v) => v
            .as_array()
            .filter(|t| t.len() <= 20)
            .and_then(|t| t.iter().map(Value::as_i64).collect::<Option<Vec<_>>>())
            .with_context(|| format!("paramètre {cle} : liste de 20 entiers max")),
    }
}

fn mots_cles(args: &Option<JsonObject>) -> Result<Vec<String>> {
    match args.as_ref().and_then(|a| a.get("mots_cles")) {
        None | Some(Value::Null) => Ok(MOTS_CLES_NOBLESSE.iter().map(|m| m.to_string()).collect()),
        Some(v) => v
            .as_array()
            .filter(|t| !t.is_empty() && t.len() <= 20)
            .and_then(|t| {
                t.iter()
                    .map(|m| {
                        m.as_str()
                            .map(|s| s.trim().to_lowercase())
                            .filter(|s| !s.is_empty() && s.len() <= 80)
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .context("paramètre mots_cles : liste de 1 à 20 textes non vides"),
    }
}

/// Audit de preuve d'une ascendance : quels liens non prouvés mènent à des
/// personnes dont les notes ou événements contiennent des mots-clés (noblesse
/// par défaut) ? Ce sont les candidats à prouver par un acte, sinon à détacher.
pub fn audit_lignee(db: &std::path::Path, args: &Option<JsonObject>) -> Result<Value> {
    let conn = connect(db)?;
    let (g, id) = charger_personne(db, args, "id")?;
    let mut racines = liste_ids(args, "racines_prouvees")?;
    if racines.is_empty() {
        racines.push(id);
    }
    if let Some(inconnue) = racines.iter().find(|r| !g.existe(**r)) {
        bail!("personne introuvable : #{inconnue}");
    }
    let mots = mots_cles(args)?;
    let extraits = extraits(&conn, &mots)?;
    let tous = g.ancetres(&racines, 0, None);
    let prouves = g.ancetres(&racines, NIVEAU_A, None);
    let mut frontiere: Vec<(i64, i64, i64)> = Vec::new();
    let mut ordonnes: Vec<i64> = prouves.iter().copied().collect();
    ordonnes.sort_unstable();
    for x in ordonnes {
        for &(p, r) in g.voisins(x, true) {
            if !prouves.contains(&p) {
                frontiere.push((r, x, p));
            }
        }
    }
    let mut liens: Vec<Value> = frontiere
        .iter()
        .map(|&(relation, enfant, parent)| {
            let branche = g.ancetres(&[parent], 0, None);
            let mut trouvees: Vec<i64> = branche
                .iter()
                .copied()
                .filter(|p| extraits.contains_key(p))
                .collect();
            trouvees.sort_unstable();
            json!({
                "relation_id": relation, "enfant_id": enfant, "enfant": g.nom(enfant),
                "parent_id": parent, "parent": g.nom(parent),
                "taille_branche": branche.len(), "correspondances": trouvees.len(),
                "exemples": trouvees.iter().take(3).map(|p| json!({
                    "id": p, "nom": g.nom(*p), "extrait": extraits[p] })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let seulement_avec = args
        .as_ref()
        .and_then(|a| a.get("tout"))
        .and_then(Value::as_bool)
        != Some(true);
    if seulement_avec {
        liens.retain(|l| l["correspondances"].as_u64().unwrap_or(0) > 0);
    }
    liens.sort_by_key(|l| std::cmp::Reverse(l["correspondances"].as_u64().unwrap_or(0)));
    let mut deja_prouvees: Vec<i64> = prouves
        .iter()
        .copied()
        .filter(|p| extraits.contains_key(p))
        .collect();
    deja_prouvees.sort_unstable();
    Ok(json!({
        "racines": racines, "mots_cles": mots,
        "ancetres_total": tous.len(), "ancetres_chaine_A": prouves.len(),
        "correspondances_total": tous.iter().filter(|p| extraits.contains_key(p)).count(),
        "correspondances_chaine_A": deja_prouvees.iter().map(|p| json!({
            "id": p, "nom": g.nom(*p), "extrait": extraits[p] })).collect::<Vec<_>>(),
        "liens_a_prouver_ou_detacher": liens,
        "conseil": "Prouver chaque lien par une lecture d'acte (ajouter_affirmation A avec lecture_id) ; à défaut, detacher_branche (réversible par rattacher_branche).",
    }))
}

/// Événement, date et lieu.
type Naissance = (i64, Option<String>, Option<String>);

/// Naissance d'une personne, pour dater une filiation sans inventer de date.
fn naissance(conn: &Connection, person: i64) -> Result<Option<Naissance>> {
    let evenements: Vec<(i64, String, Option<String>, Option<String>)> = conn
        .prepare("SELECT id, kind, date, place FROM events WHERE person_id = ?1 ORDER BY id")?
        .query_map([person], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(evenements
        .into_iter()
        .find(|(_, kind, _, _)| is_birth_kind(kind))
        .map(|(id, _, date, place)| (id, date, place)))
}

/// Filiations de l'ascendance d'une racine, classées par nombre d'ancêtres
/// de cette racine qui dépendent du lien. Par défaut, seuls les liens sans
/// preuve A sont retournés ; `tout: true` les inclut tous.
pub fn liens_a_prouver(db: &std::path::Path, args: &Option<JsonObject>) -> Result<Value> {
    let id_present = args.as_ref().and_then(|a| a.get("id")).is_some();
    let racine_present = args.as_ref().and_then(|a| a.get("racine_id")).is_some();
    if id_present && racine_present {
        bail!("fournir exactement un des deux identifiants : id ou racine_id");
    }
    let cle = if racine_present { "racine_id" } else { "id" };
    let (g, id) = charger_personne(db, args, cle)?;
    let conn = connect(db)?;
    let tous = g.ancetres(&[id], 0, None);
    let limite = limit_arg(args, "limite", 100)?;
    let tout = args
        .as_ref()
        .and_then(|a| a.get("tout"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut liens = Vec::new();
    for enfant in &tous {
        for &(parent, relation) in g.voisins(*enfant, true) {
            let niveau = g.niveau(relation);
            let dependants = g.ancetres(&[parent], 0, None).intersection(&tous).count();
            let (evenement, date, lieu) = naissance(&conn, *enfant)?
                .map(|(id, date, place)| (Some(id), date, place))
                .unwrap_or((None, None, None));
            liens.push((
                dependants,
                relation,
                json!({
                    "relation_id": relation,
                    "enfant_id": enfant,
                    "enfant": g.nom(*enfant),
                    "parent_id": parent,
                    "parent": g.nom(parent),
                    "certitude_lien": lettre(niveau),
                    "nb_ancestres_dependants": dependants,
                    "evenement_naissance_id": evenement,
                    "date": date,
                    "lieu": lieu,
                }),
                niveau,
            ));
        }
    }
    let total = liens.len();
    let sans_a = liens
        .iter()
        .filter(|(_, _, _, niveau)| *niveau < NIVEAU_A)
        .count();
    liens.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let liste: Vec<Value> = liens
        .into_iter()
        .filter(|(_, _, _, niveau)| tout || *niveau < NIVEAU_A)
        .take(limite as usize)
        .map(|(_, _, valeur, _)| valeur)
        .collect();
    Ok(json!({
        "racine": { "id": id, "nom": g.nom(id) },
        "total_liens": total,
        "sans_preuve_A": sans_a,
        "retournes": liste.len(),
        "limite": limite,
        "tout": tout,
        "liens": liste,
        "regle": "Classement par nombre d'ancêtres de la racine dépendant du lien ; date et lieu de la naissance de l'enfant.",
    }))
}

#[cfg(test)]
#[path = "graphe_tests.rs"]
pub(crate) mod tests;
