-- Schéma de la base d'enquête généalogique (SQLite ; compatible DuckDB pour l'essentiel)
-- Version : 0.14.0 (noyau v0.13.0 + extension hybride unions/citations/suggestions IA)
-- L'index FTS5 facultatif est dans schema_fts_v0140.sql.

CREATE TABLE IF NOT EXISTS schema_version (
  version     TEXT PRIMARY KEY,
  applied_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS persons (
  id          INTEGER PRIMARY KEY,
  gedcom_id   TEXT,                   -- identifiant dans le GEDCOM d'origine (@I12@), pour l'aller-retour
  full_name   TEXT NOT NULL,
  given_names TEXT,
  surname     TEXT,
  birth_name  TEXT,
  sex         TEXT,
  notes       TEXT,
  published   INTEGER NOT NULL DEFAULT 0  -- Phase 5: 1 = visible dans l'export site
);

CREATE TABLE IF NOT EXISTS sources (
  id          INTEGER PRIMARY KEY,
  label       TEXT NOT NULL,          -- ex. « AD69, recensement 1931, Lyon 2e »
  url         TEXT,
  reference   TEXT,                   -- cote, vue, page
  local_file  TEXT,                   -- image ou PDF conservé
  consulted   TEXT,                   -- date de consultation (AAAA-MM-JJ)
  published   INTEGER NOT NULL DEFAULT 0  -- Phase 5
);

CREATE TABLE IF NOT EXISTS events (
  id          INTEGER PRIMARY KEY,
  person_id   INTEGER NOT NULL REFERENCES persons(id),
  kind        TEXT NOT NULL,          -- naissance, mariage, décès, résidence, emploi…
  date        TEXT,                   -- texte libre ISO partiel (1936, 1936-05)
  place       TEXT,
  details     TEXT,
  -- Phase 3 : dates sémantiques et lieux entités (v0.11.0+)
  date_original TEXT,                 -- texte brut de la source (« vers 1936 », « entre 1900 et 1910 »)
  date_semantic TEXT,                 -- forme normalisée : about:1936 | between:1900:1910 | alt:1936:1937
  place_id    INTEGER REFERENCES places(id),  -- lien vers l'entité lieu (place texte conservée)
  published   INTEGER NOT NULL DEFAULT 0  -- Phase 5
);

CREATE TABLE IF NOT EXISTS relations (
  id          INTEGER PRIMARY KEY,
  person_a    INTEGER NOT NULL REFERENCES persons(id),
  person_b    INTEGER NOT NULL REFERENCES persons(id),
  kind        TEXT NOT NULL,           -- époux, parent, enfant, gendre…
  published   INTEGER NOT NULL DEFAULT 0  -- Phase 5
);

-- Une affirmation, sa source et son niveau de certitude.
-- A = acte vu · B = notice secondaire · C = déduction
CREATE TABLE IF NOT EXISTS evidence (
  id          INTEGER PRIMARY KEY,
  claim       TEXT NOT NULL,
  event_id    INTEGER REFERENCES events(id),
  relation_id INTEGER REFERENCES relations(id),
  source_id   INTEGER REFERENCES sources(id),
  certainty   TEXT NOT NULL CHECK (certainty IN ('A','B','C')),
  reader      TEXT,                   -- « assistant IA » ou prénom de l'humain pour une lecture d'image
  notes       TEXT
);

-- Parcours de l'arbre : parents, enfants et preuves d'un lien sans relire toute la table.
CREATE INDEX IF NOT EXISTS idx_relations_enfant ON relations(person_b, kind, person_a);
CREATE INDEX IF NOT EXISTS idx_relations_parent ON relations(person_a, kind, person_b);
CREATE INDEX IF NOT EXISTS idx_evidence_relation ON evidence(relation_id, certainty);

-- Toutes les recherches, y compris celles qui n'ont rien donné.
-- Enrichi en v0.10.0 : question_id, operator, repository, scope, query_literal,
-- spellings, filters, page_range, method, outcome, cost, resume_instructions.
CREATE TABLE IF NOT EXISTS research_log (
  id          INTEGER PRIMARY KEY,
  searched_on TEXT,
  base        TEXT NOT NULL,
  query       TEXT NOT NULL,
  period      TEXT,
  result      TEXT NOT NULL,          -- « rien », « 3 homonymes », « trouvé : … »
  next_step   TEXT,
  -- Phase 2 : colonnes enrichies (v0.10.0+)
  question_id INTEGER REFERENCES questions(id),
  operator    TEXT,                   -- qui a lancé la recherche
  repository  TEXT,                   -- base consultée (peut différer de base)
  scope       TEXT,                   -- périmètre : période, collection
  query_literal TEXT,                 -- requête exacte saisie
  spellings   TEXT,                   -- variantes orthographiques testées (JSON array)
  filters     TEXT,                   -- filtres appliqués (JSON)
  page_range  TEXT,                   -- pages examinées : « 1-17 », « scan 42 »
  method      TEXT,                   -- index | browse | API | manual
  outcome     TEXT,                   -- success | partial | none | blocked | pending
  cost        TEXT,                   -- temps ou argent dépensé
  resume_instructions TEXT            -- comment repartir de là
);

CREATE TABLE IF NOT EXISTS help_requests (
  id          INTEGER PRIMARY KEY,
  asked_on    TEXT,
  request     TEXT NOT NULL,
  answer      TEXT,
  status      TEXT DEFAULT 'ouverte'
);

-- Paramètres durables de l'enquête, lus par les outils.
-- cle 'racine_person_id' : personne racine (sosa 1) utilisee par defaut
-- pour les calculs (frontiere, manquants, tache) quand --racine est absent.
CREATE TABLE IF NOT EXISTS parametres (
  cle     TEXT PRIMARY KEY,
  valeur  TEXT NOT NULL
);

-- ============================================================
-- Phase 1 : Claims et Readings (modèle de preuves enrichi)
-- ============================================================

-- Une lecture localisée d'une source : ce que dit réellement le document.
-- Immuable par ID : une correction crée une nouvelle lecture avec `supersedes`.
CREATE TABLE IF NOT EXISTS readings (
  id              INTEGER PRIMARY KEY,
  source_id       INTEGER NOT NULL REFERENCES sources(id),
  locator_type    TEXT,                   -- scan | page | entry | region
  locator_value   TEXT,                   -- « 17 », « p. 42 », « acte n° 123 »
  region          TEXT,                   -- « [x,y,width,height] » en pixels dans l'original
  transcription   TEXT,                   -- texte lu dans le document
  translation     TEXT,                   -- traduction (facultatif)
  observation     TEXT,                   -- commentaire du lecteur
  reader          TEXT,                   -- « assistant IA » ou prénom de l'humain
  read_at         TEXT DEFAULT (datetime('now')),
  supersedes      INTEGER REFERENCES readings(id)  -- remplace une lecture antérieure
);

-- Une proposition (claim) sur un sujet : personne, événement ou relation.
-- Gère les contradictions : plusieurs readings peuvent soutenir ou contredire.
-- Immuable par ID : une correction crée un nouveau claim avec `supersedes`.
CREATE TABLE IF NOT EXISTS claims (
  id              INTEGER PRIMARY KEY,
  subject_type    TEXT NOT NULL CHECK (subject_type IN ('person','event','relation')),
  subject_id      INTEGER NOT NULL,       -- id dans la table cible (persons/events/relations)
  proposition     TEXT NOT NULL,          -- texte de l'affirmation
  status          TEXT NOT NULL DEFAULT 'proposed'
                  CHECK (status IN ('proposed','supported','disputed','rejected')),
  certainty       TEXT CHECK (certainty IN ('A','B','C')),  -- niveau global du claim
  created_by      TEXT,
  created_at      TEXT DEFAULT (datetime('now')),
  supersedes      INTEGER REFERENCES claims(id),   -- remplace un claim antérieur
  notes           TEXT
);

-- Lien entre un claim et une reading, avec la position (pour/contre/neutre).
CREATE TABLE IF NOT EXISTS claim_readings (
  id              INTEGER PRIMARY KEY,
  claim_id        INTEGER NOT NULL REFERENCES claims(id),
  reading_id      INTEGER NOT NULL REFERENCES readings(id),
  stance          TEXT NOT NULL DEFAULT 'supports'
                  CHECK (stance IN ('supports','contradicts','neutral')),
  note            TEXT,
  UNIQUE (claim_id, reading_id)
);

-- Index pour les recherches fréquentes
CREATE INDEX IF NOT EXISTS idx_readings_source ON readings(source_id);
CREATE INDEX IF NOT EXISTS idx_claims_subject ON claims(subject_type, subject_id);
CREATE INDEX IF NOT EXISTS idx_claims_status ON claims(status);
CREATE INDEX IF NOT EXISTS idx_claim_readings_claim ON claim_readings(claim_id);
CREATE INDEX IF NOT EXISTS idx_claim_readings_reading ON claim_readings(reading_id);

-- Version du schéma
INSERT OR IGNORE INTO schema_version (version) VALUES ('0.9.0');
INSERT OR IGNORE INTO schema_version (version) VALUES ('0.10.0');
INSERT OR IGNORE INTO schema_version (version) VALUES ('0.11.0');
INSERT OR IGNORE INTO schema_version (version) VALUES ('0.12.0');
INSERT OR IGNORE INTO schema_version (version) VALUES ('0.13.0');

-- ============================================================
-- Phase 5 : Publication granulaire
-- ============================================================
-- Chaque table supporte un drapeau `published` (0/1).
-- Seuls les enregistrements avec published=1 sont inclus dans l'export site.
-- Les personnes vivantes sont TOUJOURS exclues, quel que soit le drapeau.

-- Note: les colonnes published sont ajoutées par migration (migrer5),
-- car ALTER TABLE ADD COLUMN ne peut pas être dans CREATE TABLE IF NOT EXISTS
-- pour des bases existantes. Pour les nouvelles bases, elles sont incluses ci-dessous.

-- ============================================================
-- Phase 4 : Média dérivés et scellement SHA-256
-- ============================================================

-- Un fichier média (image, PDF, transcription) associé à des personnes/événements/sources.
-- Supporte les dérivés : un crop ou une page extraite d'un document parent.
CREATE TABLE IF NOT EXISTS media (
  id                  INTEGER PRIMARY KEY,
  source_id           INTEGER REFERENCES sources(id),
  filename            TEXT NOT NULL,       -- nom du fichier sur disque
  original_filename   TEXT,                -- nom original si différent
  sha256              TEXT,                -- hash SHA-256 du fichier
  media_type          TEXT NOT NULL DEFAULT 'original'
                      CHECK (media_type IN ('original','derivative','transcription')),
  -- Dérivation : ce média est extrait de...
  derived_from_media_id INTEGER REFERENCES media(id),
  derived_page        INTEGER,             -- numéro de page dans le parent (1-based)
  derived_region      TEXT,                -- « [x,y,width,height] » en pixels
  mime_type           TEXT,                -- image/jpeg, application/pdf, text/plain...
  notes               TEXT,
  created_at          TEXT DEFAULT (datetime('now')),
  published           INTEGER NOT NULL DEFAULT 0  -- Phase 5
);

-- Lien média ↔ personne
CREATE TABLE IF NOT EXISTS media_people (
  media_id    INTEGER NOT NULL REFERENCES media(id),
  person_id   INTEGER NOT NULL REFERENCES persons(id),
  role        TEXT,                        -- portrait | document | illustration
  PRIMARY KEY (media_id, person_id)
);

-- Lien média ↔ événement
CREATE TABLE IF NOT EXISTS media_events (
  media_id    INTEGER NOT NULL REFERENCES media(id),
  event_id    INTEGER NOT NULL REFERENCES events(id),
  PRIMARY KEY (media_id, event_id)
);

-- Index
CREATE INDEX IF NOT EXISTS idx_media_source ON media(source_id);
CREATE INDEX IF NOT EXISTS idx_media_sha256 ON media(sha256);
CREATE INDEX IF NOT EXISTS idx_media_derived ON media(derived_from_media_id);
CREATE INDEX IF NOT EXISTS idx_media_people_person ON media_people(person_id);
CREATE INDEX IF NOT EXISTS idx_media_events_event ON media_events(event_id);

-- ============================================================
-- Phase 3 : Lieux entités et dates sémantiques
-- ============================================================

-- Un lieu comme entité : noms historiques, coordonnées, hiérarchie.
CREATE TABLE IF NOT EXISTS places (
  id              INTEGER PRIMARY KEY,
  name            TEXT NOT NULL,          -- nom actuel
  historical_names TEXT,                  -- JSON: [{"name": "...", "from": 1800, "to": 1900}]
  latitude        REAL,
  longitude       REAL,
  precision       TEXT,                   -- exact | approximate | unknown
  parent_place_id INTEGER REFERENCES places(id),  -- hiérarchie : commune → département → région
  notes           TEXT,
  published       INTEGER NOT NULL DEFAULT 0  -- Phase 5
);

-- Index pour les recherches fréquentes
CREATE INDEX IF NOT EXISTS idx_places_name ON places(name);
CREATE INDEX IF NOT EXISTS idx_places_parent ON places(parent_place_id);

-- ============================================================
-- Phase 2 : Journal de recherche structuré
-- ============================================================

-- Une question de recherche ouverte : quel est le prochain objectif ?
CREATE TABLE IF NOT EXISTS questions (
  id              INTEGER PRIMARY KEY,
  subject_person_id INTEGER REFERENCES persons(id),  -- personne concernée (facultatif)
  question        TEXT NOT NULL,          -- ex. « Quel navire a amené Rosa à New York ? »
  priority        TEXT NOT NULL DEFAULT 'normal'
                  CHECK (priority IN ('low','normal','high')),
  state           TEXT NOT NULL DEFAULT 'open'
                  CHECK (state IN ('open','in_progress','blocked','closed')),
  next_step       TEXT,                   -- prochaine action concrète
  opened_at       TEXT DEFAULT (datetime('now')),
  closed_at       TEXT,
  closing_decision TEXT,                  -- décision de clôture si fermée
  created_by      TEXT
);

-- Une tâche de suivi liée à une question.
CREATE TABLE IF NOT EXISTS tasks (
  id              INTEGER PRIMARY KEY,
  question_id     INTEGER REFERENCES questions(id),
  description     TEXT NOT NULL,
  assignee        TEXT,                   -- humain ou « assistant IA »
  due_date        TEXT,                   -- AAAA-MM-JJ
  blocked_by      TEXT,                   -- ce qui bloque
  status          TEXT NOT NULL DEFAULT 'pending'
                  CHECK (status IN ('pending','done','abandoned')),
  result          TEXT,                   -- résultat si terminée
  created_at      TEXT DEFAULT (datetime('now')),
  completed_at    TEXT
);

-- Index pour les recherches fréquentes
CREATE INDEX IF NOT EXISTS idx_questions_subject ON questions(subject_person_id);
CREATE INDEX IF NOT EXISTS idx_questions_state ON questions(state);
CREATE INDEX IF NOT EXISTS idx_tasks_question ON tasks(question_id);
CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status);
-- Extension hybride v0.14.0 intégrée à schema.sql pour les nouvelles bases
-- et appliquée par migrate_v0130_to_v0140.py sur une base v0.13.0.
-- Les tables v0.13.0 restent les tables de référence : aucune colonne n'est
-- ajoutée à persons/events/relations/evidence, afin de préserver les outils
-- et les insertions existantes. Les vues en français sont des projections en
-- lecture seule ; les écritures passent par les tables sous-jacentes.
-- foreign_keys est activé par init_db.py et par la migration, pas globalement
-- par ce fichier, afin de ne pas changer le comportement des connexions existantes.

-- Bornes ISO facultatives pour un événement. La date texte et date_semantic
-- restent dans events ; ces bornes sont des aides de recherche, pas une preuve.
CREATE TABLE IF NOT EXISTS event_date_bounds (
  event_id      INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
  date_min      TEXT,                   -- ISO YYYY-MM-DD, borne basse facultative
  date_max      TEXT,                   -- ISO YYYY-MM-DD, borne haute facultative
  bound_basis   TEXT NOT NULL DEFAULT 'manuel',
  notes         TEXT
);

-- Métadonnées d'une union. L'identifiant public de l'union est relation_id :
-- il réutilise l'identifiant de la relation « époux » existante, ce qui conserve
-- les preuves (evidence) et les claims qui pointent déjà sur cette relation.
CREATE TABLE IF NOT EXISTS union_details (
  relation_id   INTEGER PRIMARY KEY REFERENCES relations(id) ON DELETE CASCADE,
  gedcom_xref   TEXT UNIQUE,            -- xref FAM du GEDCOM, si disponible
  type_union    TEXT NOT NULL DEFAULT 'mariage'
                CHECK (type_union IN ('mariage', 'union_libre', 'pacs', 'autre')),
  date_texte    TEXT,
  date_min      TEXT,                   -- ISO YYYY-MM-DD
  date_max      TEXT,                   -- ISO YYYY-MM-DD
  lieu          TEXT,
  place_id      INTEGER REFERENCES places(id),
  notes         TEXT,
  created_at    TEXT NOT NULL DEFAULT (datetime('now')),
  updated_at    TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Type de filiation porté par chaque lien parent/enfant. Une ligne par relation
-- permet de distinguer père/mère sans supposer leur sexe ni leur nombre.
CREATE TABLE IF NOT EXISTS parentage_details (
  relation_id   INTEGER PRIMARY KEY REFERENCES relations(id) ON DELETE CASCADE,
  lien_type     TEXT NOT NULL DEFAULT 'inconnu'
                CHECK (lien_type IN ('biologique', 'adoptif', 'reconnu', 'inconnu', 'autre')),
  notes         TEXT
);

-- Qualité de la source lue, distincte du niveau de preuve A/B/C de evidence.
-- « inconnue » est le défaut honnête pour les lectures déjà présentes.
CREATE TABLE IF NOT EXISTS citation_details (
  reading_id    INTEGER PRIMARY KEY REFERENCES readings(id) ON DELETE CASCADE,
  qualite       TEXT NOT NULL DEFAULT 'inconnue'
                CHECK (qualite IN ('primaire', 'secondaire', 'derivee', 'douteuse', 'inconnue')),
  media_id      INTEGER REFERENCES media(id),
  notes         TEXT
);

-- Rattachement direct d'une lecture à une cible structurée. Les quatre FK sont
-- explicites ; target_key et field_name non nuls rendent l'unicité fiable même
-- avec des colonnes NULL (contrairement à une clé primaire polymorphique).
CREATE TABLE IF NOT EXISTS reading_targets (
  id                INTEGER PRIMARY KEY,
  reading_id        INTEGER NOT NULL REFERENCES readings(id) ON DELETE CASCADE,
  target_key        TEXT NOT NULL,
  person_id         INTEGER REFERENCES persons(id) ON DELETE CASCADE,
  event_id          INTEGER REFERENCES events(id) ON DELETE CASCADE,
  relation_id       INTEGER REFERENCES relations(id) ON DELETE CASCADE,
  union_relation_id INTEGER REFERENCES relations(id) ON DELETE CASCADE,
  field_name        TEXT NOT NULL DEFAULT '',
  CHECK ((person_id IS NOT NULL) + (event_id IS NOT NULL)
       + (relation_id IS NOT NULL) + (union_relation_id IS NOT NULL) = 1),
  CHECK (target_key = CASE
    WHEN person_id IS NOT NULL THEN 'person:' || person_id
    WHEN event_id IS NOT NULL THEN 'event:' || event_id
    WHEN relation_id IS NOT NULL THEN 'relation:' || relation_id
    WHEN union_relation_id IS NOT NULL THEN 'union:' || union_relation_id
  END),
  UNIQUE (reading_id, target_key, field_name)
);

CREATE INDEX IF NOT EXISTS idx_reading_targets_reading ON reading_targets(reading_id);
CREATE INDEX IF NOT EXISTS idx_reading_targets_key ON reading_targets(target_key);
CREATE INDEX IF NOT EXISTS idx_union_details_xref ON union_details(gedcom_xref);
CREATE INDEX IF NOT EXISTS idx_event_date_bounds_min ON event_date_bounds(date_min);
CREATE INDEX IF NOT EXISTS idx_event_date_bounds_max ON event_date_bounds(date_max);

-- File de suggestions IA. Une suggestion n'est jamais appliquée par une
-- déclencheur : payload_json doit être validé par l'application et par un humain.
-- Les FK explicites évitent un cible_id polymorphique non vérifiable. Pour une
-- création, cible_id et toutes les FK de cible restent NULL.
CREATE TABLE IF NOT EXISTS suggestions_ia (
  id              INTEGER PRIMARY KEY,
  type_action     TEXT NOT NULL CHECK (type_action IN (
                    'creer_personne', 'modifier_personne', 'lier_union',
                    'fusionner_doublon', 'ajouter_citation', 'corriger_event',
                    'autre')),
  cible_type      TEXT CHECK (cible_type IN (
                    'personne', 'evenement', 'relation', 'union', 'source', 'citation')),
  cible_id        INTEGER,
  person_id       INTEGER REFERENCES persons(id),
  event_id        INTEGER REFERENCES events(id),
  relation_id     INTEGER REFERENCES relations(id),
  union_relation_id INTEGER REFERENCES relations(id),
  source_id       INTEGER REFERENCES sources(id),
  reading_id      INTEGER REFERENCES readings(id),
  payload_json    TEXT NOT NULL,       -- JSON validé par l'application avant application
  justification   TEXT,
  confiance       REAL CHECK (confiance BETWEEN 0.0 AND 1.0),
  modele_ia       TEXT NOT NULL,
  prompt_hash     TEXT,
  statut          TEXT NOT NULL DEFAULT 'en_attente'
                  CHECK (statut IN ('en_attente', 'validee', 'rejetee', 'appliquee')),
  commentaire_rev TEXT,
  created_at      TEXT NOT NULL DEFAULT (datetime('now')),
  reviewed_at     TEXT,
  applied_at      TEXT,
  applied_by      TEXT,
  CHECK (
    (cible_id IS NULL AND person_id IS NULL AND event_id IS NULL
     AND relation_id IS NULL AND union_relation_id IS NULL
     AND source_id IS NULL AND reading_id IS NULL)
    OR
    (cible_id IS NOT NULL AND
     (person_id IS NOT NULL) + (event_id IS NOT NULL)
     + (relation_id IS NOT NULL) + (union_relation_id IS NOT NULL)
     + (source_id IS NOT NULL) + (reading_id IS NOT NULL) = 1)
  ),
  CHECK (cible_id IS NULL OR
    (cible_type IS 'personne' AND person_id IS cible_id) OR
    (cible_type IS 'evenement' AND event_id IS cible_id) OR
    (cible_type IS 'relation' AND relation_id IS cible_id) OR
    (cible_type IS 'union' AND union_relation_id IS cible_id) OR
    (cible_type IS 'source' AND source_id IS cible_id) OR
    (cible_type IS 'citation' AND reading_id IS cible_id)
  )
);

CREATE INDEX IF NOT EXISTS idx_suggestions_statut ON suggestions_ia(statut, created_at);
CREATE INDEX IF NOT EXISTS idx_suggestions_cible ON suggestions_ia(cible_type, cible_id);

-- Projection française de persons, sans dupliquer les dates dans persons.
-- Chaque CTE choisit un seul événement ; texte, bornes et lieu joignent ensuite
-- cet identifiant, afin de ne jamais mélanger deux naissances ou deux décès.
CREATE VIEW IF NOT EXISTS personnes AS
WITH naissance AS (
  SELECT person_id, MIN(id) AS event_id
  FROM events
  WHERE kind IN ('naissance', 'birth')
  GROUP BY person_id
),
deces AS (
  SELECT person_id, MIN(id) AS event_id
  FROM events
  WHERE kind IN ('décès', 'deces', 'death')
  GROUP BY person_id
)
SELECT
  p.id,
  p.gedcom_id AS gedcom_xref,
  p.surname AS nom,
  p.given_names AS prenoms,
  COALESCE(p.sex, 'U') AS sexe,
  ne.date AS naissance_texte,
  nb.date_min AS naissance_min,
  nb.date_max AS naissance_max,
  ne.place AS naissance_lieu,
  de.date AS deces_texte,
  db.date_min AS deces_min,
  db.date_max AS deces_max,
  de.place AS deces_lieu,
  p.notes,
  p.published
FROM persons p
LEFT JOIN naissance n ON n.person_id = p.id
LEFT JOIN events ne ON ne.id = n.event_id
LEFT JOIN event_date_bounds nb ON nb.event_id = ne.id
LEFT JOIN deces d ON d.person_id = p.id
LEFT JOIN events de ON de.id = d.event_id
LEFT JOIN event_date_bounds db ON db.event_id = de.id;

-- Une union utilise l'ID de la relation de couple existante. Ses date et lieu
-- explicites sont dans union_details : on ne les déduit jamais d'un événement
-- personnel, qui pourrait concerner un autre conjoint.
CREATE VIEW IF NOT EXISTS unions AS
SELECT
  r.id AS id,
  d.gedcom_xref,
  COALESCE(d.type_union,
    CASE WHEN r.kind = 'époux' THEN 'mariage' ELSE 'autre' END) AS type_union,
  d.date_texte,
  d.date_min,
  d.date_max,
  d.lieu,
  d.notes,
  r.published,
  r.id AS relation_id
FROM relations r
LEFT JOIN union_details d ON d.relation_id = r.id
WHERE r.kind IN ('époux', 'union', 'mariage') OR d.relation_id IS NOT NULL;

CREATE VIEW IF NOT EXISTS union_conjoints AS
SELECT u.id AS union_id, r.person_a AS personne_id, 'conjoint' AS role
FROM unions u JOIN relations r ON r.id = u.id
UNION
SELECT u.id AS union_id, r.person_b AS personne_id, 'conjoint' AS role
FROM unions u JOIN relations r ON r.id = u.id;

-- Vue détaillée : une ligne par lien parent/enfant. union_id est l'ID de la
-- relation de couple lorsqu'elle est trouvée, sinon l'ID du lien parent lui-même.
CREATE VIEW IF NOT EXISTS union_parent_links AS
SELECT
  pr.id AS parent_relation_id,
  COALESCE((
    SELECT sr.id FROM relations sr
    WHERE sr.kind IN ('époux', 'union', 'mariage')
      AND (
        (sr.person_a = pr.person_a AND EXISTS (
          SELECT 1 FROM relations other
          WHERE other.kind = 'parent' AND other.person_b = pr.person_b
            AND other.person_a = sr.person_b AND other.id <> pr.id))
        OR
        (sr.person_b = pr.person_a AND EXISTS (
          SELECT 1 FROM relations other
          WHERE other.kind = 'parent' AND other.person_b = pr.person_b
            AND other.person_a = sr.person_a AND other.id <> pr.id))
      )
    ORDER BY sr.id LIMIT 1
  ), pr.id) AS union_id,
  pr.person_b AS enfant_id,
  pr.person_a AS parent_id,
  COALESCE(pd.lien_type, 'inconnu') AS lien_type,
  p.sex AS parent_sex
FROM relations pr
JOIN persons p ON p.id = pr.person_a
LEFT JOIN parentage_details pd ON pd.relation_id = pr.id
WHERE pr.kind = 'parent';

-- Projection proche de la proposition : une ligne par union et enfant. La vue
-- union_parent_links conserve le détail si plusieurs liens ou sexes sont ambigus.
CREATE VIEW IF NOT EXISTS union_enfants AS
SELECT
  union_id,
  enfant_id,
  COALESCE(MAX(CASE WHEN parent_sex = 'M' THEN lien_type END), 'inconnu') AS lien_pere,
  COALESCE(MAX(CASE WHEN parent_sex = 'F' THEN lien_type END), 'inconnu') AS lien_mere
FROM union_parent_links
GROUP BY union_id, enfant_id;

-- Les citations sont une projection des readings immuables. Le chemin et le
-- SHA-256 viennent de media, jamais d'une seconde copie dans citation_details.
CREATE VIEW IF NOT EXISTS citations AS
SELECT
  r.id AS id,
  r.source_id,
  COALESCE(r.locator_value, r.locator_type) AS localisation,
  r.transcription AS extrait_texte,
  COALESCE(cd.qualite, 'inconnue') AS qualite,
  m.filename AS media_chemin,
  m.sha256 AS media_sha256,
  r.read_at AS created_at
FROM readings r
LEFT JOIN citation_details cd ON cd.reading_id = r.id
LEFT JOIN media m ON m.id = cd.media_id;

-- Vue de compatibilité pour la proposition, mais les écritures utilisent
-- reading_targets et ses FK explicites.
CREATE VIEW IF NOT EXISTS liens_citations AS
SELECT
  reading_id AS citation_id,
  CASE
    WHEN person_id IS NOT NULL THEN 'personne'
    WHEN event_id IS NOT NULL THEN 'evenement'
    WHEN relation_id IS NOT NULL THEN 'relation'
    WHEN union_relation_id IS NOT NULL THEN 'union'
  END AS cible_type,
  COALESCE(person_id, event_id, relation_id, union_relation_id) AS cible_id,
  NULLIF(field_name, '') AS champ
FROM reading_targets;

INSERT OR IGNORE INTO schema_version (version) VALUES ('0.14.0');
