-- Extension v0.15.0 : lieux racontés, faits partagés et leurs preuves.
-- S'ajoute à schema.sql (v0.14.0) ; appliquée par init_db.py sur une base neuve
-- et par migrate_v0140_to_v0150.py sur une base v0.14.0.
-- Strictement additive : aucune table ni colonne existante n'est modifiée.
--
-- events reste la table des faits d'UNE personne (naissance, mariage, décès…).
-- stories porte ce qui concerne plusieurs personnes, un lieu, ou un récit.
--
-- Les clés vers persons, stories, places et media sont sans CASCADE quand une
-- suppression ferait perdre un récit : elle est alors refusée, jamais muette.

-- Vocabulaires : une ligne à ajouter suffit pour un nouveau type, sans migration.
CREATE TABLE IF NOT EXISTS place_kinds (
  code   TEXT PRIMARY KEY,
  label  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS story_kinds (
  code   TEXT PRIMARY KEY,
  label  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS place_roles (
  code   TEXT PRIMARY KEY,
  label  TEXT NOT NULL
);

INSERT OR IGNORE INTO place_kinds (code, label) VALUES
  ('maison', 'Maison'), ('ferme', 'Ferme'), ('chateau', 'Château'),
  ('moulin', 'Moulin'), ('eglise', 'Église ou chapelle'), ('cimetiere', 'Cimetière'),
  ('commerce', 'Commerce ou atelier'), ('ecole', 'École'), ('hameau', 'Hameau ou village'),
  ('commune', 'Commune'), ('paroisse', 'Paroisse'), ('departement', 'Département'),
  ('region', 'Région'), ('pays', 'Pays'), ('champ_de_bataille', 'Champ de bataille'),
  ('navire', 'Navire'), ('autre', 'Autre');

INSERT OR IGNORE INTO story_kinds (code, label) VALUES
  ('bataille', 'Bataille'), ('campagne', 'Campagne militaire'), ('pelerinage', 'Pèlerinage'),
  ('voyage', 'Voyage'), ('migration', 'Migration'), ('proces', 'Procès'),
  ('construction', 'Construction ou travaux'), ('vente', 'Vente ou transmission'),
  ('incendie', 'Incendie ou destruction'), ('catastrophe', 'Catastrophe ou épidémie'),
  ('fete', 'Fête ou cérémonie'), ('metier', 'Vie de métier'),
  ('anecdote', 'Anecdote'), ('tradition', 'Tradition familiale'), ('autre', 'Autre');

INSERT OR IGNORE INTO place_roles (code, label) VALUES
  ('habitant', 'Habitant'), ('proprietaire', 'Propriétaire'), ('seigneur', 'Seigneur'),
  ('locataire', 'Locataire ou fermier'), ('constructeur', 'Constructeur'),
  ('employe', 'Employé'), ('ne', 'Né en ce lieu'), ('mort', 'Mort en ce lieu'),
  ('inhume', 'Inhumé en ce lieu'), ('autre', 'Autre');

-- Complément d'un lieu de places (nom, noms anciens, coordonnées, hiérarchie).
CREATE TABLE IF NOT EXISTS place_details (
  place_id    INTEGER PRIMARY KEY REFERENCES places(id) ON DELETE CASCADE,
  kind        TEXT NOT NULL DEFAULT 'autre' REFERENCES place_kinds(code),
  address     TEXT,                   -- masquer à l'export si un occupant est vivant
  history     TEXT,                   -- présentation longue du lieu
  date_min    TEXT,                   -- existence du lieu, ISO YYYY-MM-DD
  date_max    TEXT
);

-- Un fait raconté, partagé ou non : bataille, pèlerinage, construction…
CREATE TABLE IF NOT EXISTS stories (
  id              INTEGER PRIMARY KEY,
  title           TEXT NOT NULL CHECK (trim(title) <> ''),
  kind            TEXT NOT NULL DEFAULT 'autre' REFERENCES story_kinds(code),
  date            TEXT,               -- texte, comme events.date
  date_semantic   TEXT,               -- forme normalisée, comme events.date_semantic
  date_min        TEXT,               -- ISO YYYY-MM-DD, pour trier et chercher
  date_max        TEXT,
  narrative       TEXT,               -- le récit, sans limite de longueur
  parent_story_id INTEGER REFERENCES stories(id),  -- bataille dans une campagne, chapitre
  position        INTEGER NOT NULL DEFAULT 0,      -- ordre parmi les chapitres
  notes           TEXT,               -- remarques de travail, hors récit
  created_by      TEXT,
  created_at      TEXT NOT NULL DEFAULT (datetime('now')),
  updated_at      TEXT NOT NULL DEFAULT (datetime('now')),
  published       INTEGER NOT NULL DEFAULT 0,
  CHECK (parent_story_id IS NULL OR parent_story_id <> id)
);

CREATE TABLE IF NOT EXISTS story_people (
  id          INTEGER PRIMARY KEY,
  story_id    INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
  person_id   INTEGER NOT NULL REFERENCES persons(id),
  role        TEXT NOT NULL DEFAULT 'participant',  -- combattant, pèlerin, témoin…
  notes       TEXT,
  UNIQUE (story_id, person_id, role)
);

-- Un récit peut passer par plusieurs lieux (étapes d'un pèlerinage).
CREATE TABLE IF NOT EXISTS story_places (
  id          INTEGER PRIMARY KEY,
  story_id    INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
  place_id    INTEGER NOT NULL REFERENCES places(id),
  role        TEXT NOT NULL DEFAULT 'principal',    -- principal, départ, étape, arrivée
  position    INTEGER NOT NULL DEFAULT 0,
  UNIQUE (story_id, place_id, role)
);

-- Un récit peut citer des événements déjà saisis, sans les recopier.
CREATE TABLE IF NOT EXISTS story_events (
  story_id    INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
  event_id    INTEGER NOT NULL REFERENCES events(id) ON DELETE CASCADE,
  PRIMARY KEY (story_id, event_id)
);

-- Qui a habité, possédé ou construit quoi, et quand.
CREATE TABLE IF NOT EXISTS person_places (
  id          INTEGER PRIMARY KEY,
  person_id   INTEGER NOT NULL REFERENCES persons(id),
  place_id    INTEGER NOT NULL REFERENCES places(id),
  role        TEXT NOT NULL DEFAULT 'habitant' REFERENCES place_roles(code),
  date        TEXT,                   -- texte : « vers 1620 », « de 1579 à 1621 »
  date_min    TEXT,
  date_max    TEXT,
  notes       TEXT,
  published   INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS media_places (
  media_id    INTEGER NOT NULL REFERENCES media(id),
  place_id    INTEGER NOT NULL REFERENCES places(id),
  role        TEXT,                   -- photo, plan, carte postale, acte
  caption     TEXT,
  position    INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (media_id, place_id)
);

CREATE TABLE IF NOT EXISTS media_stories (
  media_id    INTEGER NOT NULL REFERENCES media(id),
  story_id    INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
  role        TEXT,
  caption     TEXT,
  position    INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (media_id, story_id)
);

-- Preuves des récits et des lieux, avec les mêmes niveaux que evidence.
-- Table à part : claims et reading_targets ont des CHECK fermés, que SQLite ne
-- sait élargir qu'en recréant des tables de plusieurs milliers de lignes.
CREATE TABLE IF NOT EXISTS chronicle_evidence (
  id               INTEGER PRIMARY KEY,
  claim            TEXT NOT NULL CHECK (trim(claim) <> ''),
  story_id         INTEGER REFERENCES stories(id) ON DELETE CASCADE,
  story_person_id  INTEGER REFERENCES story_people(id) ON DELETE CASCADE,
  place_id         INTEGER REFERENCES places(id) ON DELETE CASCADE,
  person_place_id  INTEGER REFERENCES person_places(id) ON DELETE CASCADE,
  source_id        INTEGER REFERENCES sources(id),
  reading_id       INTEGER REFERENCES readings(id),
  certainty        TEXT NOT NULL CHECK (certainty IN ('A','B','C')),
  stance           TEXT NOT NULL DEFAULT 'supports'
                   CHECK (stance IN ('supports','contradicts','neutral')),
  notes            TEXT,
  created_by       TEXT,
  created_at       TEXT NOT NULL DEFAULT (datetime('now')),
  CHECK ((story_id IS NOT NULL) + (story_person_id IS NOT NULL)
       + (place_id IS NOT NULL) + (person_place_id IS NOT NULL) = 1),
  -- A = acte lu : une lecture est exigée. B = source citée. C = déduction.
  CHECK (certainty <> 'A' OR reading_id IS NOT NULL),
  CHECK (certainty <> 'B' OR source_id IS NOT NULL OR reading_id IS NOT NULL)
);

CREATE INDEX IF NOT EXISTS idx_place_details_kind ON place_details(kind);
CREATE INDEX IF NOT EXISTS idx_stories_dates ON stories(date_min, date_max);
CREATE INDEX IF NOT EXISTS idx_stories_parent ON stories(parent_story_id, position);
CREATE INDEX IF NOT EXISTS idx_story_people_person ON story_people(person_id);
CREATE INDEX IF NOT EXISTS idx_story_places_place ON story_places(place_id);
CREATE INDEX IF NOT EXISTS idx_story_events_event ON story_events(event_id);
CREATE INDEX IF NOT EXISTS idx_person_places_person ON person_places(person_id);
CREATE INDEX IF NOT EXISTS idx_person_places_place ON person_places(place_id, date_min);
CREATE INDEX IF NOT EXISTS idx_media_places_place ON media_places(place_id);
CREATE INDEX IF NOT EXISTS idx_media_stories_story ON media_stories(story_id);
CREATE INDEX IF NOT EXISTS idx_events_place ON events(place_id);
CREATE INDEX IF NOT EXISTS idx_chronicle_story ON chronicle_evidence(story_id);
CREATE INDEX IF NOT EXISTS idx_chronicle_story_person ON chronicle_evidence(story_person_id);
CREATE INDEX IF NOT EXISTS idx_chronicle_place ON chronicle_evidence(place_id);
CREATE INDEX IF NOT EXISTS idx_chronicle_person_place ON chronicle_evidence(person_place_id);

-- Tout ce qui s'est passé dans un lieu : récits et événements personnels reliés.
CREATE VIEW IF NOT EXISTS chronique_lieux AS
SELECT sp.place_id, 'recit' AS origine, s.id AS origine_id, s.kind AS type,
       s.title AS titre, s.date AS date_texte, s.date_min, s.date_max,
       NULL AS person_id, s.published
FROM story_places sp JOIN stories s ON s.id = sp.story_id
UNION ALL
SELECT e.place_id, 'evenement', e.id, e.kind, p.full_name, e.date,
       b.date_min, b.date_max, e.person_id, e.published
FROM events e
JOIN persons p ON p.id = e.person_id
LEFT JOIN event_date_bounds b ON b.event_id = e.id
WHERE e.place_id IS NOT NULL;

-- La vie d'une personne : ses événements, les récits où elle figure, ses lieux.
CREATE VIEW IF NOT EXISTS chronique_personnes AS
SELECT e.person_id, 'evenement' AS origine, e.id AS origine_id, e.kind AS type,
       COALESCE(e.details, '') AS titre, NULL AS role, e.date AS date_texte,
       b.date_min, b.date_max, e.published
FROM events e LEFT JOIN event_date_bounds b ON b.event_id = e.id
UNION ALL
SELECT sp.person_id, 'recit', s.id, s.kind, s.title, sp.role, s.date,
       s.date_min, s.date_max, s.published
FROM story_people sp JOIN stories s ON s.id = sp.story_id
UNION ALL
SELECT pp.person_id, 'lieu', pp.id, COALESCE(d.kind, 'autre'), pl.name, pp.role, pp.date,
       pp.date_min, pp.date_max, pp.published
FROM person_places pp
JOIN places pl ON pl.id = pp.place_id
LEFT JOIN place_details d ON d.place_id = pl.id;

INSERT OR IGNORE INTO schema_version (version) VALUES ('0.15.0');
