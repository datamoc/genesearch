//! Données géographiques locales, avec téléchargement à la demande des dumps
//! GeoNames des pays manquants (règle du 31/12/2026).
//!
//! Les localités proviennent des extraits GeoNames `data/{CC}.txt` (FR.txt au
//! départ, puis les pays téléchargés à la demande) et les frontières de
//! Natural Earth. Les coordonnées sont toujours en WGS84 et les positions
//! GeoJSON sont conservées dans l'ordre `(longitude, latitude)`.
//!
//! Réseau : uniquement des GET vers `download.geonames.org` quand un lieu non
//! localisé mentionne un pays reconnu (`country_hint`) — seul le code pays
//! est demandé, aucune donnée personnelle ne sort. Les fichiers atterrissent
//! dans `data/` et sont rechargés sans réseau aux démarrages suivants.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

use crate::model::{normalize, normalize_key};

/// Niveau de certitude attribué à toute correspondance proposée par ce module.
pub const CERTAINTY_LEVEL: char = 'C';

const CERTAINTY_NOTE: &str =
    "Correspondance indicative de niveau C, à vérifier contre les sources généalogiques.";

/// Une localité ou un site GeoNames (classes P et S uniquement).
#[derive(Clone, Debug, PartialEq)]
pub struct GeoPlace {
    pub id: i64,
    pub nom: String,
    pub noms_alternatifs: Vec<String>,
    pub latitude: f64,
    pub longitude: f64,
    /// Code ISO du pays, tel que GeoNames l'écrit.
    pub country: String,
    /// Code GeoNames de la première division administrative (région en France).
    pub admin1: Option<String>,
    /// Code GeoNames de la deuxième division administrative (département en France).
    pub admin2: Option<String>,
    pub feature_class: String,
    pub feature_code: String,
    pub population: i64,
}

/// Frontière d'un pays Natural Earth.
///
/// `polygons` contient des polygones, eux-mêmes composés d'anneaux, eux-mêmes
/// composés de positions `(longitude, latitude)`. Le premier anneau d'un
/// polygone est son anneau extérieur ; les suivants sont ses trous. L'ordre et
/// le groupement du GeoJSON sont préservés.
#[derive(Clone, Debug, PartialEq)]
pub struct Boundary {
    pub nom: String,
    pub polygons: Vec<Vec<Vec<(f64, f64)>>>,
}

/// Résultat de la recherche d'un libellé de lieu.
///
/// Chaque variante conserve le libellé brut dans `brut` et porte une note
/// explicative dans `note`. `Ambiguous` ne choisit aucun candidat.
#[derive(Clone, Debug, PartialEq)]
pub enum GeoMatch {
    Exact {
        brut: String,
        place: GeoPlace,
        note: String,
    },
    Approximate {
        brut: String,
        place: GeoPlace,
        note: String,
    },
    Ambiguous {
        brut: String,
        candidates: Vec<GeoPlace>,
        note: String,
    },
    NotFound {
        brut: String,
        note: String,
    },
}

/// Instantané en mémoire des données géographiques disponibles hors ligne.
#[derive(Clone, Debug)]
pub struct GeoData {
    places: Vec<GeoPlace>,
    boundaries: Arc<[Boundary]>,
    error: Option<String>,
    index: HashMap<String, Vec<usize>>,
}

impl GeoData {
    /// Charge les dumps pays `data/{CC}.txt` présents (FR.txt au départ,
    /// puis ceux téléchargés à la demande) et
    /// `ne_110m_admin_0_countries.geojson`, depuis le répertoire `data`
    /// placé à côté de l'exécutable ou au-dessus. Aucun accès réseau.
    pub fn load_default() -> Result<Self> {
        let data_dir = data_dir().context("Dossier data introuvable à côté de l’application")?;
        Self::load_from_dir(&data_dir)
    }

    /// Construit un état explicitement indisponible, par exemple après une
    /// erreur de chargement que l'appelant souhaite afficher sans la propager.
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            places: Vec::new(),
            boundaries: Arc::default(),
            error: Some(message.into()),
            index: HashMap::new(),
        }
    }

    /// Candidats du pays nommé par le libellé. Sans pays nommé, ceux d'un pays
    /// plein d'homonymes ne comptent que s'ils sont seuls.
    fn in_country(&self, candidates: &[usize], country: Option<&str>) -> Vec<usize> {
        let keep = |wanted: &dyn Fn(&str) -> bool| {
            candidates
                .iter()
                .copied()
                .filter(|&index| wanted(&self.places[index].country))
                .collect::<Vec<_>>()
        };
        if let Some(country) = country {
            return keep(&|code| code == country);
        }
        let usual = keep(&|code| code != LARGE_COUNTRY);
        if usual.is_empty() {
            candidates.to_vec()
        } else {
            usual
        }
    }

    pub fn places(&self) -> &[GeoPlace] {
        &self.places
    }

    pub fn boundaries(&self) -> &Arc<[Boundary]> {
        &self.boundaries
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Recherche une localité dans le libellé brut.
    ///
    /// La localité est lue après « [variante] - » lorsque ce préfixe est
    /// présent, sinon avant la première virgule. La casse, les accents et les
    /// espaces sont normalisés. Les noms alternatifs GeoNames sont indexés.
    /// Aucun choix n'est fait par population, par ordre du fichier ou par
    /// proximité : les homonymes non départagés restent ambigus.
    pub fn locate(&self, place_brut: &str) -> GeoMatch {
        let brut = place_brut.to_string();
        if let Some(error) = &self.error {
            return GeoMatch::NotFound {
                brut,
                note: format!("Données géographiques indisponibles : {error}"),
            };
        }

        let extracted = extract_locality(place_brut);
        let query = normalize_key(extracted.locality);
        if query.is_empty() {
            return GeoMatch::NotFound {
                brut,
                note: "Le libellé ne contient aucune localité exploitable.".to_string(),
            };
        }

        let named = self.index.get(&query).cloned().unwrap_or_default();
        let country = country_hint(place_brut);
        let original_candidates = self.in_country(&named, country);
        if original_candidates.is_empty() && !named.is_empty() {
            return GeoMatch::NotFound {
                brut,
                note: format!(
                    "« {} » existe ailleurs, mais pas dans le pays du libellé ({}).",
                    extracted.locality,
                    country.unwrap_or_default()
                ),
            };
        }
        if original_candidates.is_empty() {
            return GeoMatch::NotFound {
                brut,
                note: format!(
                    "Aucune localité de classe P ou S ne correspond à « {} » après normalisation.",
                    extracted.locality
                ),
            };
        }

        let department = match department_hint(place_brut) {
            Ok(department) => department,
            Err(note) => {
                return GeoMatch::Ambiguous {
                    brut,
                    candidates: places_at(&self.places, &original_candidates),
                    note: format!("{note} Aucun candidat n'a été choisi arbitrairement."),
                };
            }
        };

        let candidates = if let Some(department) = department {
            original_candidates
                .iter()
                .copied()
                .filter(|&index| {
                    self.places[index]
                        .admin2
                        .as_deref()
                        .is_some_and(|code| code.eq_ignore_ascii_case(department.code))
                })
                .collect::<Vec<_>>()
        } else {
            original_candidates.clone()
        };

        if candidates.is_empty() {
            let note = department.map_or_else(
                || "Aucun candidat ne subsiste après le filtrage administratif.".to_string(),
                |department| {
                    format!(
                        "La localité « {} » a des candidats GeoNames, mais aucun ne porte le code admin2 {} ({}). Les homonymes situés ailleurs n'ont pas été substitués.",
                        extracted.locality, department.code, department.name
                    )
                },
            );
            return GeoMatch::NotFound { brut, note };
        }

        if candidates.len() > 1 {
            let context = department.map_or_else(
                || {
                    "Plusieurs localités distinctes portent ce nom ou ce nom alternatif. ".to_string()
                        + "Préciser un département dans le libellé permet parfois de les départager."
                },
                |department| {
                    format!(
                        "Le département {} ({}) a été appliqué, mais plusieurs localités distinctes subsistent.",
                        department.name, department.code
                    )
                },
            );
            return GeoMatch::Ambiguous {
                brut,
                candidates: places_at(&self.places, &candidates),
                note: format!(
                    "{context} Candidats : {}. {CERTAINTY_NOTE}",
                    candidate_summary(&self.places, &candidates)
                ),
            };
        }

        let place = self.places[candidates[0]].clone();
        let primary_match = normalize_key(&place.nom) == query;
        let department_disambiguated = department.is_some() && original_candidates.len() > 1;
        let approximate = extracted.transformed || !primary_match || department_disambiguated;

        let mut reasons = Vec::new();
        if extracted.bracket_variant {
            reasons.push("localité extraite après la variante entre crochets".to_string());
        } else if extracted.comma {
            reasons.push("localité extraite avant la première virgule".to_string());
        }
        if !primary_match {
            reasons.push("correspondance avec un nom alternatif GeoNames".to_string());
        }
        if let Some(department) = department {
            reasons.push(format!(
                "contexte admin2 {} ({}) vérifié",
                department.code, department.name
            ));
            if department_disambiguated {
                reasons.push("département utilisé pour lever l'ambiguïté".to_string());
            }
        }
        if reasons.is_empty() {
            reasons.push("nom principal unique après normalisation".to_string());
        }

        let note = format!("{} ; {CERTAINTY_NOTE}", reasons.join(" ; "));
        if approximate {
            GeoMatch::Approximate { brut, place, note }
        } else {
            GeoMatch::Exact { brut, place, note }
        }
    }

    fn load_from_dir(data_dir: &Path) -> Result<Self> {
        let boundaries_path = data_dir.join("ne_110m_admin_0_countries.geojson");
        let boundaries = fs::read_to_string(&boundaries_path)
            .with_context(|| format!("Impossible de lire {}", boundaries_path.display()))?;
        // Tous les dumps pays présents : FR.txt au départ, puis les pays
        // téléchargés à la demande ({CC}.txt, code ISO alpha-2 en majuscules).
        let mut files: Vec<PathBuf> = fs::read_dir(data_dir)
            .with_context(|| format!("Impossible de lire {}", data_dir.display()))?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| is_country_file(path))
            .collect();
        files.sort();
        ensure!(
            !files.is_empty(),
            "Aucun dump pays GeoNames ({{CC}}.txt) dans {}",
            data_dir.display()
        );
        let mut places = Vec::new();
        for path in &files {
            let text = fs::read_to_string(path)
                .with_context(|| format!("Impossible de lire {}", path.display()))?;
            places.extend(parse_places(&text)?);
        }
        Self::from_parsed(places, &boundaries)
    }

    #[cfg(test)]
    fn from_sources(places: &str, boundaries: &str) -> Result<Self> {
        Self::from_parsed(parse_places(places)?, boundaries)
    }

    fn from_parsed(places: Vec<GeoPlace>, boundaries: &str) -> Result<Self> {
        let boundaries = parse_boundaries(boundaries)?;
        let index = build_index(&places);
        Ok(Self {
            places,
            boundaries: boundaries.into(),
            error: None,
            index,
        })
    }
}

/// Le répertoire `data` (à côté de l'exécutable ou au-dessus), s'il existe.
pub fn data_dir() -> Option<PathBuf> {
    crate::portable::find("data/ne_110m_admin_0_countries.geojson")
        .and_then(|file| file.parent().map(Path::to_path_buf))
}

/// Vrai pour un dump pays GeoNames : `{CC}.txt`, code ISO alpha-2 en
/// majuscules (FR.txt, DE.txt, …).
fn is_country_file(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "txt")
        && path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem.len() == 2 && stem.chars().all(|c| c.is_ascii_uppercase()))
}

/// Noms de pays reconnus dans un libellé de lieu → code ISO alpha-2 du dump
/// GeoNames (`{CC}.zip` sur download.geonames.org). Les clés sont comparées
/// après `normalize_key` (minuscules, sans accents) ; les variantes à
/// plusieurs mots ou avec tiret sont listées telles quelles.
const COUNTRY_NAMES: &[(&str, &str)] = &[
    ("DE", "allemagne"),
    ("DE", "germany"),
    ("DE", "deutschland"),
    ("CH", "suisse"),
    ("CH", "switzerland"),
    ("CH", "schweiz"),
    ("LU", "luxembourg"),
    ("LU", "luxemburg"),
    ("BE", "belgique"),
    ("BE", "belgium"),
    ("BE", "belgien"),
    ("AT", "autriche"),
    ("AT", "austria"),
    ("AT", "osterreich"),
    ("IT", "italie"),
    ("IT", "italy"),
    ("IT", "italia"),
    ("NL", "pays-bas"),
    ("NL", "pays bas"),
    ("NL", "netherlands"),
    ("NL", "nederland"),
    ("NL", "hollande"),
    ("GB", "royaume-uni"),
    ("GB", "royaume uni"),
    ("GB", "united kingdom"),
    ("GB", "angleterre"),
    ("GB", "england"),
    ("GB", "grande-bretagne"),
    ("ES", "espagne"),
    ("ES", "spain"),
    ("PT", "portugal"),
    ("PL", "pologne"),
    ("PL", "poland"),
    ("US", "etats-unis"),
    ("US", "etats unis"),
    ("US", "usa"),
    ("US", "united states"),
    ("MA", "maroc"),
    ("MA", "morocco"),
    ("DZ", "algerie"),
    ("DZ", "algeria"),
    ("FR", "france"),
];

/// Le code pays mentionné dans le libellé (mots entiers, casse et accents
/// normalisés), ou None. Renvoie aussi « FR » : l'appelant ignore les pays
/// dont le dump est déjà présent dans `data/`.
pub fn country_hint(place_brut: &str) -> Option<&'static str> {
    let phrase = format!(" {} ", normalize_key(place_brut));
    COUNTRY_NAMES
        .iter()
        .find(|(_, name)| phrase.contains(&format!(" {} ", normalize_key(name))))
        .map(|(code, _)| *code)
}

/// Pays dont le dump compte plus d'un million de sites (classe S) et dont les
/// villes reprennent souvent un nom européen : seules ses localités sont gardées.
const LARGE_COUNTRY: &str = "US";

/// Taille admise d'une archive ; la plus grosse utile, US.zip, fait 71 Mo.
const MAX_ARCHIVE: u64 = 128 * 1024 * 1024;

/// L'hôte des dumps GeoNames (GET seuls, aucune donnée personnelle).
const GEONAMES_DUMPS: &str = "https://download.geonames.org/export/dump";

/// Télécharge le dump GeoNames d'un pays et extrait `{CC}.txt` dans
/// `data_dir`. Sans effet si le fichier existe déjà (cache local). GET seul :
/// seul le code pays est demandé, aucune donnée personnelle ne sort.
pub fn download_country(data_dir: &Path, code: &str) -> Result<PathBuf> {
    download_country_from(GEONAMES_DUMPS, data_dir, code)
}

fn download_country_from(host: &str, data_dir: &Path, code: &str) -> Result<PathBuf> {
    ensure!(
        code.len() == 2 && code.chars().all(|c| c.is_ascii_uppercase()),
        "Code pays invalide : {code:?}"
    );
    let destination = data_dir.join(format!("{code}.txt"));
    if destination.exists() {
        return Ok(destination);
    }
    let url = format!("{host}/{code}.zip");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .http_status_as_error(false)
        .https_only(!cfg!(test))
        .build()
        .into();
    let mut response = agent
        .get(&url)
        .call()
        .map_err(|error| anyhow::anyhow!("Téléchargement de {url} : {error}"))?;
    let status = response.status().as_u16();
    ensure!(status == 200, "Téléchargement de {url} : HTTP {status}");
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_ARCHIVE)
        .read_to_vec()
        .map_err(|error| anyhow::anyhow!("Lecture de {url} : {error}"))?;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|error| anyhow::anyhow!("Archive ZIP illisible ({url}) : {error}"))?;
    // Les dumps GeoNames contiennent aussi un readme.txt : on vise
    // exactement l'entrée {CC}.txt.
    let expected = format!("{code}.txt");
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|error| anyhow::anyhow!("Entrée ZIP illisible ({url}) : {error}"))?;
        let name = entry
            .name()
            .map(|name| name.to_string())
            .unwrap_or_default();
        if name != expected {
            continue;
        }
        // Écriture atomique : fichier .part puis renommage. Ligne par ligne :
        // US.txt fait 307 Mo avant le tri.
        let part = data_dir.join(format!("{code}.txt.part"));
        let write = || -> std::io::Result<()> {
            let mut output = std::io::BufWriter::new(fs::File::create(&part)?);
            for line in std::io::BufReader::new(entry).lines() {
                let line = line?;
                if code != LARGE_COUNTRY || line.split('\t').nth(6) == Some("P") {
                    writeln!(output, "{line}")?;
                }
            }
            output.flush()
        };
        write().with_context(|| format!("Extraction de {url} vers {}", part.display()))?;
        fs::rename(&part, &destination).with_context(|| {
            format!(
                "Impossible de renommer {} en {}",
                part.display(),
                destination.display()
            )
        })?;
        return Ok(destination);
    }
    bail!("Entrée {expected} absente de l’archive {url}");
}

#[derive(Clone, Copy)]
struct Department {
    code: &'static str,
    name: &'static str,
}

struct Extracted<'a> {
    locality: &'a str,
    transformed: bool,
    bracket_variant: bool,
    comma: bool,
}

fn extract_locality(raw: &str) -> Extracted<'_> {
    let trimmed = raw.trim();
    for (close, _) in trimmed.match_indices(']') {
        if !trimmed[..close].contains('[') {
            continue;
        }
        let after = trimmed[close + 1..].trim_start();
        if let Some(after_dash) = after.strip_prefix('-') {
            let remainder = after_dash.trim_start();
            let end = remainder.find(',').unwrap_or(remainder.len());
            return Extracted {
                locality: remainder[..end].trim(),
                transformed: true,
                bracket_variant: true,
                comma: end != remainder.len(),
            };
        }
    }

    let end = trimmed.find(',').unwrap_or(trimmed.len());
    Extracted {
        locality: trimmed[..end].trim(),
        transformed: end != trimmed.len(),
        bracket_variant: false,
        comma: end != trimmed.len(),
    }
}

fn build_index(places: &[GeoPlace]) -> HashMap<String, Vec<usize>> {
    let mut index: HashMap<String, Vec<usize>> = HashMap::new();
    for (place_index, place) in places.iter().enumerate() {
        let mut keys = HashSet::new();
        keys.insert(normalize_key(&place.nom));
        keys.extend(
            place
                .noms_alternatifs
                .iter()
                .map(|name| normalize_key(name)),
        );
        keys.retain(|key| !key.is_empty());
        for key in keys {
            index.entry(key).or_default().push(place_index);
        }
    }
    index
}

fn places_at(places: &[GeoPlace], indices: &[usize]) -> Vec<GeoPlace> {
    indices.iter().map(|&index| places[index].clone()).collect()
}

fn candidate_summary(places: &[GeoPlace], indices: &[usize]) -> String {
    const MAX_SHOWN: usize = 8;
    let mut labels = indices
        .iter()
        .take(MAX_SHOWN)
        .map(|&index| {
            let place = &places[index];
            format!(
                "{} [id {}, admin1 {}, admin2 {}, {}, {}]",
                place.nom,
                place.id,
                place.admin1.as_deref().unwrap_or("?"),
                place.admin2.as_deref().unwrap_or("?"),
                place.latitude,
                place.longitude
            )
        })
        .collect::<Vec<_>>()
        .join(" ; ");
    if indices.len() > MAX_SHOWN {
        labels.push_str(&format!(" ; … {} autres", indices.len() - MAX_SHOWN));
    }
    labels
}

fn parse_places(source: &str) -> Result<Vec<GeoPlace>> {
    let mut places = Vec::new();
    for (line_index, line) in source.lines().enumerate() {
        let line_number = line_index + 1;
        if line.trim().is_empty() {
            continue;
        }
        let columns = line.split('\t').collect::<Vec<_>>();
        if columns.len() != 19 {
            bail!(
                "FR.txt ligne {line_number} : 19 colonnes GeoNames attendues, {} trouvées",
                columns.len()
            );
        }
        if !matches!(columns[6], "P" | "S") {
            continue;
        }

        let parse_error = |field: &str| format!("FR.txt ligne {line_number} : {field} invalide");
        let id = columns[0]
            .parse::<i64>()
            .map_err(|_| anyhow::anyhow!(parse_error("geonameid")))?;
        let latitude = columns[4]
            .parse::<f64>()
            .map_err(|_| anyhow::anyhow!(parse_error("latitude")))?;
        let longitude = columns[5]
            .parse::<f64>()
            .map_err(|_| anyhow::anyhow!(parse_error("longitude")))?;
        if !latitude.is_finite()
            || !longitude.is_finite()
            || !(-90.0..=90.0).contains(&latitude)
            || !(-180.0..=180.0).contains(&longitude)
        {
            bail!("FR.txt ligne {line_number} : coordonnées WGS84 hors limites");
        }
        let population = columns[14]
            .parse::<i64>()
            .map_err(|_| anyhow::anyhow!(parse_error("population")))?;

        let mut alternate_names = Vec::new();
        let mut seen = HashSet::new();
        for name in columns[3]
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if seen.insert(name.to_string()) {
                alternate_names.push(name.to_string());
            }
        }

        places.push(GeoPlace {
            id,
            nom: columns[1].to_string(),
            noms_alternatifs: alternate_names,
            latitude,
            longitude,
            country: columns[8].to_string(),
            admin1: non_empty(columns[10]),
            admin2: non_empty(columns[11]),
            feature_class: columns[6].to_string(),
            feature_code: columns[7].to_string(),
            population,
        });
    }
    Ok(places)
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn parse_boundaries(source: &str) -> Result<Vec<Boundary>> {
    let root: Value = serde_json::from_str(source).context("GeoJSON des frontières invalide")?;
    let features = root
        .get("features")
        .and_then(Value::as_array)
        .context("GeoJSON des frontières : tableau 'features' absent")?;
    let mut boundaries = Vec::new();

    for (feature_index, feature) in features.iter().enumerate() {
        let properties = feature.get("properties");
        let name = properties
            .and_then(|properties| properties.get("NAME"))
            .and_then(Value::as_str)
            .or_else(|| {
                properties
                    .and_then(|properties| properties.get("ADMIN"))
                    .and_then(Value::as_str)
            })
            .unwrap_or_default()
            .trim()
            .to_string();
        let Some(geometry) = feature.get("geometry") else {
            continue;
        };
        if geometry.is_null() {
            continue;
        }
        let geometry_type = geometry.get("type").and_then(Value::as_str);
        let coordinates = geometry.get("coordinates");
        let mut polygons = Vec::new();
        match geometry_type {
            Some("Polygon") => {
                let coordinates = coordinates.with_context(|| {
                    format!("GeoJSON feature {feature_index} ({name}) : coordinates absentes")
                })?;
                polygons.push(parse_polygon(coordinates).with_context(|| {
                    format!("GeoJSON feature {feature_index} ({name}) : Polygon invalide")
                })?);
            }
            Some("MultiPolygon") => {
                let coordinates = coordinates.and_then(Value::as_array).with_context(|| {
                    format!("GeoJSON feature {feature_index} ({name}) : MultiPolygon invalide")
                })?;
                for polygon in coordinates {
                    polygons.push(parse_polygon(polygon).with_context(|| {
                        format!("GeoJSON feature {feature_index} ({name}) : polygone invalide")
                    })?);
                }
            }
            _ => continue,
        }
        if !polygons.is_empty() {
            boundaries.push(Boundary {
                nom: name,
                polygons,
            });
        }
    }
    Ok(boundaries)
}

fn parse_polygon(value: &Value) -> Result<Vec<Vec<(f64, f64)>>> {
    value
        .as_array()
        .context("coordonnées de Polygon : tableau d'anneaux attendu")?
        .iter()
        .map(parse_ring)
        .collect()
}

fn parse_ring(value: &Value) -> Result<Vec<(f64, f64)>> {
    value
        .as_array()
        .context("anneau GeoJSON : tableau de positions attendu")?
        .iter()
        .map(parse_position)
        .collect()
}

fn parse_position(value: &Value) -> Result<(f64, f64)> {
    let position = value
        .as_array()
        .context("position GeoJSON : tableau [longitude, latitude] attendu")?;
    if position.len() < 2 {
        bail!("position GeoJSON incomplète");
    }
    let longitude = position[0]
        .as_f64()
        .context("longitude GeoJSON non numérique")?;
    let latitude = position[1]
        .as_f64()
        .context("latitude GeoJSON non numérique")?;
    if !longitude.is_finite()
        || !latitude.is_finite()
        || !(-180.0..=180.0).contains(&longitude)
        || !(-90.0..=90.0).contains(&latitude)
    {
        bail!("position GeoJSON hors limites WGS84");
    }
    Ok((longitude, latitude))
}

fn department_hint(raw: &str) -> Result<Option<Department>, String> {
    let mut hints: Vec<Department> = Vec::new();
    for component in raw.split(',').skip(1).map(str::trim) {
        if let Some(department) = find_department(component)
            && !hints.iter().any(|hint| hint.code == department.code)
        {
            hints.push(department);
        }
    }
    match hints.len() {
        0 => Ok(None),
        1 => Ok(hints.pop()),
        _ => Err(format!(
            "Le libellé mentionne plusieurs départements contradictoires : {}.",
            hints
                .iter()
                .map(|hint| format!("{} ({})", hint.name, hint.code))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn find_department(component: &str) -> Option<Department> {
    let key = department_key(component);
    if key.is_empty() {
        return None;
    }
    DEPARTEMENTS
        .iter()
        .copied()
        .map(|(code, name)| Department { code, name })
        .find(|department| {
            department_key(department.code) == key || department_key(department.name) == key
        })
}

fn department_key(text: &str) -> String {
    normalize(text)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

// Codes admin2 GeoNames usuels pour la France. Les clés sont comparées après
// suppression des accents, de la casse et de la ponctuation : « Côte d’Or »,
// « Cote d'Or » et « cote-dor » désignent donc la même entrée.
const DEPARTEMENTS: &[(&str, &str)] = &[
    ("01", "Ain"),
    ("02", "Aisne"),
    ("03", "Allier"),
    ("04", "Alpes-de-Haute-Provence"),
    ("05", "Hautes-Alpes"),
    ("06", "Alpes-Maritimes"),
    ("07", "Ardèche"),
    ("08", "Ardennes"),
    ("09", "Ariège"),
    ("10", "Aube"),
    ("11", "Aude"),
    ("12", "Aveyron"),
    ("13", "Bouches-du-Rhône"),
    ("14", "Calvados"),
    ("15", "Cantal"),
    ("16", "Charente"),
    ("17", "Charente-Maritime"),
    ("18", "Cher"),
    ("19", "Corrèze"),
    ("2A", "Corse-du-Sud"),
    ("2B", "Haute-Corse"),
    ("21", "Côte-d'Or"),
    ("22", "Côtes-d'Armor"),
    ("23", "Creuse"),
    ("24", "Dordogne"),
    ("25", "Doubs"),
    ("26", "Drôme"),
    ("27", "Eure"),
    ("28", "Eure-et-Loir"),
    ("29", "Finistère"),
    ("30", "Gard"),
    ("31", "Haute-Garonne"),
    ("32", "Gers"),
    ("33", "Gironde"),
    ("34", "Hérault"),
    ("35", "Ille-et-Vilaine"),
    ("36", "Indre"),
    ("37", "Indre-et-Loire"),
    ("38", "Isère"),
    ("39", "Jura"),
    ("40", "Landes"),
    ("41", "Loir-et-Cher"),
    ("42", "Loire"),
    ("43", "Haute-Loire"),
    ("44", "Loire-Atlantique"),
    ("45", "Loiret"),
    ("46", "Lot"),
    ("47", "Lot-et-Garonne"),
    ("48", "Lozère"),
    ("49", "Maine-et-Loire"),
    ("50", "Manche"),
    ("51", "Marne"),
    ("52", "Haute-Marne"),
    ("53", "Mayenne"),
    ("54", "Meurthe-et-Moselle"),
    ("55", "Meuse"),
    ("56", "Morbihan"),
    ("57", "Moselle"),
    ("58", "Nièvre"),
    ("59", "Nord"),
    ("60", "Oise"),
    ("61", "Orne"),
    ("62", "Pas-de-Calais"),
    ("63", "Puy-de-Dôme"),
    ("64", "Pyrénées-Atlantiques"),
    ("65", "Hautes-Pyrénées"),
    ("66", "Pyrénées-Orientales"),
    ("67", "Bas-Rhin"),
    ("68", "Haut-Rhin"),
    ("69", "Rhône"),
    ("70", "Haute-Saône"),
    ("71", "Saône-et-Loire"),
    ("72", "Sarthe"),
    ("73", "Savoie"),
    ("74", "Haute-Savoie"),
    ("75", "Paris"),
    ("76", "Seine-Maritime"),
    ("77", "Seine-et-Marne"),
    ("78", "Yvelines"),
    ("79", "Deux-Sèvres"),
    ("80", "Somme"),
    ("81", "Tarn"),
    ("82", "Tarn-et-Garonne"),
    ("83", "Var"),
    ("84", "Vaucluse"),
    ("85", "Vendée"),
    ("86", "Vienne"),
    ("87", "Haute-Vienne"),
    ("88", "Vosges"),
    ("89", "Yonne"),
    ("90", "Territoire de Belfort"),
    ("91", "Essonne"),
    ("92", "Hauts-de-Seine"),
    ("93", "Seine-Saint-Denis"),
    ("94", "Val-de-Marne"),
    ("95", "Val-d'Oise"),
    ("971", "Guadeloupe"),
    ("972", "Martinique"),
    ("973", "Guyane"),
    ("974", "La Réunion"),
    ("975", "Saint-Pierre-et-Miquelon"),
    ("976", "Mayotte"),
    ("977", "Saint-Barthélemy"),
    ("978", "Saint-Martin"),
    ("984", "Terres australes françaises"),
    ("986", "Wallis-et-Futuna"),
    ("987", "Polynésie française"),
    ("988", "Nouvelle-Calédonie"),
    ("989", "Clipperton"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn row(
        id: i64,
        name: &str,
        alternates: &str,
        latitude: f64,
        longitude: f64,
        feature_class: &str,
        admin1: &str,
        admin2: &str,
        population: i64,
    ) -> String {
        format!(
            "{id}\t{name}\t{name}\t{alternates}\t{latitude}\t{longitude}\t{feature_class}\tPPL\tFR\t\t{admin1}\t{admin2}\t\t\t{population}\t\t0\tEurope/Paris\t2024-01-01"
        )
    }

    fn places_fixture() -> String {
        [
            row(
                1,
                "Paris",
                "Lutetia, Ville Lumière",
                48.8566,
                2.3522,
                "P",
                "11",
                "75",
                2_000_000,
            ),
            row(
                2,
                "Saint-Martin",
                "Saint Martin",
                45.0,
                6.0,
                "P",
                "84",
                "74",
                100,
            ),
            row(
                3,
                "Saint-Martin",
                "Saint Martin",
                46.0,
                5.0,
                "P",
                "84",
                "01",
                900_000,
            ),
            row(
                4,
                "Église du village",
                "Eglise du village",
                47.0,
                4.0,
                "S",
                "27",
                "21",
                0,
            ),
            row(5, "Forêt exclue", "", 44.0, 3.0, "T", "84", "74", 0),
        ]
        .join("\n")
    }

    fn boundaries_fixture() -> &'static str {
        r#"{
            "type": "FeatureCollection",
            "features": [
                {
                    "type": "Feature",
                    "properties": {"NAME": "France", "ADMIN": "République française", "AUTRE": 1},
                    "geometry": {
                        "type": "Polygon",
                        "coordinates": [
                            [[2.0, 46.0], [3.0, 46.0], [3.0, 47.0], [2.0, 46.0]],
                            [[2.2, 46.2], [2.3, 46.2], [2.2, 46.3], [2.2, 46.2]]
                        ]
                    }
                },
                {
                    "type": "Feature",
                    "properties": {"NAME": null, "ADMIN": "Multi"},
                    "geometry": {
                        "type": "MultiPolygon",
                        "coordinates": [
                            [[[0.0, 0.0], [1.0, 0.0], [0.0, 0.0]]],
                            [
                                [[10.0, 10.0], [11.0, 10.0], [10.0, 10.0]],
                                [[10.1, 10.1], [10.2, 10.1], [10.1, 10.1]]
                            ]
                        ]
                    }
                },
                {
                    "type": "Feature",
                    "properties": {"NAME": "Point ignoré"},
                    "geometry": {"type": "Point", "coordinates": [0.0, 0.0]}
                }
            ]
        }"#
    }

    fn fixture() -> GeoData {
        GeoData::from_sources(&places_fixture(), boundaries_fixture()).unwrap()
    }

    #[test]
    fn charge_seulement_les_classes_p_et_s() {
        let data = fixture();
        assert_eq!(data.places().len(), 4);
        assert!(data.places().iter().all(|place| place.id != 5));
        assert_eq!(
            data.places()[0].noms_alternatifs,
            ["Lutetia", "Ville Lumière"]
        );
        assert_eq!(data.places()[0].admin2.as_deref(), Some("75"));
        assert_eq!(data.places()[3].feature_class, "S");
        assert_eq!(data.error(), None);
    }

    #[test]
    fn exact_et_nom_alternatif_conservent_le_libelle_brut() {
        let data = fixture();
        match data.locate("  PARIS  ") {
            GeoMatch::Exact { brut, place, note } => {
                assert_eq!(brut, "  PARIS  ");
                assert_eq!(place.id, 1);
                assert!(note.contains("niveau C"));
            }
            other => panic!("résultat inattendu : {other:?}"),
        }
        match data.locate("Lutetia") {
            GeoMatch::Approximate { brut, place, .. } => {
                assert_eq!(brut, "Lutetia");
                assert_eq!(place.id, 1);
            }
            other => panic!("résultat inattendu : {other:?}"),
        }
        match data.locate("Paris, France") {
            GeoMatch::Approximate { place, .. } => assert_eq!(place.id, 1),
            other => panic!("résultat inattendu : {other:?}"),
        }
    }

    #[test]
    fn homonymes_ne_sont_jamais_departages_par_la_population() {
        let data = fixture();
        match data.locate("Saint-Martin") {
            GeoMatch::Ambiguous {
                brut,
                candidates,
                note,
            } => {
                assert_eq!(brut, "Saint-Martin");
                assert_eq!(candidates.len(), 2);
                assert!(note.contains("département"));
            }
            other => panic!("résultat inattendu : {other:?}"),
        }
    }

    #[test]
    fn departement_en_nom_ou_en_code_leve_une_ambiguite() {
        let data = fixture();
        for raw in [
            "Saint-Martin, Haute-Savoie, France",
            "Saint-Martin, 74, France",
        ] {
            match data.locate(raw) {
                GeoMatch::Approximate { brut, place, .. } => {
                    assert_eq!(brut, raw);
                    assert_eq!(place.id, 2);
                }
                other => panic!("résultat inattendu pour {raw} : {other:?}"),
            }
        }
        match data.locate("Saint-Martin, 01, France") {
            GeoMatch::Approximate { place, .. } => assert_eq!(place.id, 3),
            other => panic!("résultat inattendu : {other:?}"),
        }
        assert!(matches!(
            data.locate("Saint-Martin, 75, France"),
            GeoMatch::NotFound { .. }
        ));
    }

    #[test]
    fn variante_entre_crochets_est_ignoree_pour_la_localite() {
        let data = fixture();
        let raw = "[Martinville] - Saint-Martin, Haute-Savoie, France";
        match data.locate(raw) {
            GeoMatch::Approximate { brut, place, note } => {
                assert_eq!(brut, raw);
                assert_eq!(place.id, 2);
                assert!(note.contains("crochets"));
            }
            other => panic!("résultat inattendu : {other:?}"),
        }
        match data.locate("[Ancienne Lutetia] - Paris") {
            GeoMatch::Approximate { place, .. } => assert_eq!(place.id, 1),
            other => panic!("résultat inattendu : {other:?}"),
        }
    }

    #[test]
    fn polygons_et_multipolygones_conservent_leurs_anneaux() {
        let data = fixture();
        assert_eq!(data.boundaries().len(), 2);
        let france = &data.boundaries()[0];
        assert_eq!(france.nom, "France");
        assert_eq!(france.polygons.len(), 1);
        assert_eq!(france.polygons[0].len(), 2);
        assert_eq!(france.polygons[0][0][0], (2.0, 46.0));

        let multi = &data.boundaries()[1];
        assert_eq!(multi.nom, "Multi");
        assert_eq!(multi.polygons.len(), 2);
        assert_eq!(multi.polygons[0].len(), 1);
        assert_eq!(multi.polygons[1].len(), 2);
        assert_eq!(multi.polygons[1][0][1], (11.0, 10.0));
    }

    #[test]
    fn etat_indisponible_est_explicite() {
        let data = GeoData::unavailable("fichier absent");
        assert!(data.places().is_empty());
        assert!(data.boundaries().is_empty());
        assert_eq!(data.error(), Some("fichier absent"));
        match data.locate("Paris") {
            GeoMatch::NotFound { brut, note } => {
                assert_eq!(brut, "Paris");
                assert!(note.contains("fichier absent"));
            }
            other => panic!("résultat inattendu : {other:?}"),
        }
    }

    #[test]
    fn country_hint_reconnait_les_pays_dans_le_libelle() {
        assert_eq!(
            country_hint("Bibiche, Moselle, Grand-Est (Lorraine), France"),
            Some("FR")
        );
        assert_eq!(country_hint("Saarbrücken, Allemagne"), Some("DE"));
        assert_eq!(country_hint("Sarre, Deutschland"), Some("DE"));
        assert_eq!(country_hint("Genève, Suisse"), Some("CH"));
        assert_eq!(country_hint("Luxembourg, Luxembourg"), Some("LU"));
        assert_eq!(country_hint("Liège, Belgique"), Some("BE"));
        assert_eq!(country_hint("Vienne, AUTRICHE"), Some("AT"));
        assert_eq!(country_hint("New York, États-Unis"), Some("US"));
        assert_eq!(country_hint("Bibiche, Moselle"), None);
        // Pas de faux positif par sous-chaîne : « Irlande » n'est pas dans la table.
        assert_eq!(country_hint("Dublin, Irlande"), None);
    }

    #[test]
    fn load_from_dir_charge_tous_les_dumps_pays_presents() {
        let folder =
            std::env::temp_dir().join(format!("arbre-gpui-geo-multi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("FR.txt"), places_fixture()).unwrap();
        // Un second pays : une localité absente du fixture FR.
        let de = row(99, "Saarbrücken", "", 49.24, 7.0, "P", "10", "", 180_000)
            .replace("\tFR\t", "\tDE\t");
        std::fs::write(folder.join("DE.txt"), de).unwrap();
        std::fs::write(
            folder.join("ne_110m_admin_0_countries.geojson"),
            boundaries_fixture(),
        )
        .unwrap();
        // Un fichier qui n'est pas un dump pays est ignoré.
        std::fs::write(folder.join("readme.txt"), "pas un dump").unwrap();

        let data = GeoData::load_from_dir(&folder).unwrap();
        assert!(data.places().iter().any(|place| place.nom == "Paris"));
        assert!(data.places().iter().any(|place| place.nom == "Saarbrücken"));
        assert!(!matches!(
            data.locate("Saarbrücken, Allemagne"),
            GeoMatch::NotFound { .. }
        ));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn le_pays_du_libelle_ecarte_les_homonymes_etrangers() {
        let ailleurs = |id, country: &str| {
            row(id, "Paris", "", 33.6, -95.5, "P", "TX", "277", 25_000)
                .replace("\tFR\t", &format!("\t{country}\t"))
        };
        let source = [places_fixture(), ailleurs(20, "US")].join("\n");
        let data = GeoData::from_sources(&source, boundaries_fixture()).unwrap();
        let id = |label: &str| match data.locate(label) {
            GeoMatch::Exact { place, .. } | GeoMatch::Approximate { place, .. } => Some(place.id),
            _ => None,
        };
        assert_eq!(id("Paris"), Some(1));
        assert_eq!(id("Paris, France"), Some(1));
        assert_eq!(id("Paris, Texas, États-Unis"), Some(20));
        // Un pays pas encore chargé : non trouvé, donc téléchargé ensuite.
        assert!(matches!(
            data.locate("Paris, Allemagne"),
            GeoMatch::NotFound { .. }
        ));
        // Hors des États-Unis, un homonyme étranger reste une ambiguïté.
        let source = [places_fixture(), ailleurs(21, "CH")].join("\n");
        let data = GeoData::from_sources(&source, boundaries_fixture()).unwrap();
        assert!(matches!(data.locate("Paris"), GeoMatch::Ambiguous { .. }));
    }

    #[test]
    fn download_country_extrait_le_txt_et_utilise_le_cache() {
        use std::io::Read;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let kept = std::sync::Arc::clone(&hits);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buffer = [0; 2048];
                let _ = stream.read(&mut buffer);
                kept.fetch_add(1, Ordering::SeqCst);
                // ZIP en mémoire : un readme.txt AVANT DE.txt (comme les
                // vrais dumps GeoNames) pour couvrir le piège d'extraction.
                let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
                writer
                    .start_file("readme.txt", zip::write::SimpleFileOptions::default())
                    .unwrap();
                writer.write_all(b"lisez-moi").unwrap();
                writer
                    .start_file("DE.txt", zip::write::SimpleFileOptions::default())
                    .unwrap();
                writer.write_all(b"99\tSaarbrucken\tSaarbrucken\t\t49.24\t7.0\tP\tPPL\tDE\t\t10\t\t\t\t180000\t\t0\tEurope/Berlin\t2024-01-01\n").unwrap();
                let cursor = writer.finish().unwrap();
                let body = cursor.into_inner();
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    )
                    .as_bytes(),
                );
                let _ = stream.write_all(&body);
            }
        });
        let folder =
            std::env::temp_dir().join(format!("arbre-gpui-geo-download-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();

        let path = download_country_from(&address, &folder, "DE").unwrap();
        assert_eq!(path, folder.join("DE.txt"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("Saarbrucken"));

        // Second appel : cache local, aucune requête HTTP supplémentaire.
        let before = hits.load(Ordering::SeqCst);
        download_country_from(&address, &folder, "DE").unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), before);

        // Codes invalides refusés sans réseau.
        assert!(download_country_from(&address, &folder, "de").is_err());
        assert!(download_country_from(&address, &folder, "FRA").is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Validation manuelle contre le vrai serveur GeoNames (réseau) :
    /// `cargo test --offline download_reel -- --ignored`.
    #[test]
    #[ignore]
    fn download_reel_dun_pays_depuis_geonames() {
        let folder =
            std::env::temp_dir().join(format!("arbre-gpui-geo-reel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        // CH est le plus petit dump (2,6 Mo).
        let path = download_country(&folder, "CH").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.lines().count() > 1000, "dump CH inattendu");
        // Le dump extrait se parse avec le parseur de l'application.
        let places = parse_places(&text).unwrap();
        assert!(!places.is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
