-- Extension facultative v0.14.0 : recherche plein texte FTS5.
-- À appliquer après schema.sql, qui contient déjà l'extension hybride. Si SQLite
-- est compilé sans FTS5, la base reste utilisable sans cet index ; les tables de
-- référence et les vues ne dépendent pas de recherche_fts.
-- Les déclencheurs sont recréés à chaque application : --fts-only peut ainsi
-- réparer une base v0.14.0 créée avec une version antérieure de ce script.

CREATE VIRTUAL TABLE IF NOT EXISTS recherche_fts USING fts5(
  cible_type UNINDEXED,
  cible_id   UNINDEXED,
  titre,
  lieux,
  texte,
  tokenize = 'unicode61 remove_diacritics 2'
);

DROP TRIGGER IF EXISTS trg_personnes_fts_ai;
DROP TRIGGER IF EXISTS trg_personnes_fts_au;
DROP TRIGGER IF EXISTS trg_personnes_fts_ad;
DROP TRIGGER IF EXISTS trg_events_fts_ai;
DROP TRIGGER IF EXISTS trg_events_fts_au;
DROP TRIGGER IF EXISTS trg_events_fts_ad;
DROP TRIGGER IF EXISTS trg_events_fts_person_ai;
DROP TRIGGER IF EXISTS trg_events_fts_person_au;
DROP TRIGGER IF EXISTS trg_events_fts_person_ad;
DROP TRIGGER IF EXISTS trg_readings_fts_ai;
DROP TRIGGER IF EXISTS trg_readings_fts_au;
DROP TRIGGER IF EXISTS trg_readings_fts_ad;

CREATE TRIGGER trg_personnes_fts_ai AFTER INSERT ON persons BEGIN
  INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
  VALUES (
    'personne', NEW.id, COALESCE(NEW.full_name, ''),
    COALESCE((SELECT group_concat(place, ' ') FROM events
              WHERE person_id = NEW.id AND place IS NOT NULL), ''),
    COALESCE(NEW.notes, '')
  );
END;

CREATE TRIGGER trg_personnes_fts_au AFTER UPDATE ON persons BEGIN
  DELETE FROM recherche_fts WHERE cible_type = 'personne' AND cible_id = OLD.id;
  INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
  VALUES (
    'personne', NEW.id, COALESCE(NEW.full_name, ''),
    COALESCE((SELECT group_concat(place, ' ') FROM events
              WHERE person_id = NEW.id AND place IS NOT NULL), ''),
    COALESCE(NEW.notes, '')
  );
END;

CREATE TRIGGER trg_personnes_fts_ad AFTER DELETE ON persons BEGIN
  DELETE FROM recherche_fts WHERE cible_type = 'personne' AND cible_id = OLD.id;
END;

CREATE TRIGGER trg_events_fts_ai AFTER INSERT ON events BEGIN
  INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
  VALUES (
    'evenement', NEW.id, COALESCE(NEW.kind, ''), COALESCE(NEW.place, ''),
    COALESCE(NEW.date, '') || ' ' || COALESCE(NEW.date_original, '') || ' ' ||
    COALESCE(NEW.date_semantic, '') || ' ' || COALESCE(NEW.details, '')
  );
END;

CREATE TRIGGER trg_events_fts_au AFTER UPDATE ON events BEGIN
  DELETE FROM recherche_fts WHERE cible_type = 'evenement' AND cible_id = OLD.id;
  INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
  VALUES (
    'evenement', NEW.id, COALESCE(NEW.kind, ''), COALESCE(NEW.place, ''),
    COALESCE(NEW.date, '') || ' ' || COALESCE(NEW.date_original, '') || ' ' ||
    COALESCE(NEW.date_semantic, '') || ' ' || COALESCE(NEW.details, '')
  );
END;

CREATE TRIGGER trg_events_fts_ad AFTER DELETE ON events BEGIN
  DELETE FROM recherche_fts WHERE cible_type = 'evenement' AND cible_id = OLD.id;
END;

-- Les lieux des événements font partie de la fiche personne indexée. Ces
-- déclencheurs maintiennent cette projection après les écritures événements ;
-- lors d'un changement de propriétaire, OLD et NEW sont tous deux rafraîchis.
CREATE TRIGGER trg_events_fts_person_ai AFTER INSERT ON events BEGIN
  DELETE FROM recherche_fts
  WHERE cible_type = 'personne' AND cible_id = NEW.person_id;
  INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
  SELECT 'personne', p.id, COALESCE(p.full_name, ''),
         COALESCE((SELECT group_concat(e.place, ' ') FROM events e
                   WHERE e.person_id = p.id AND e.place IS NOT NULL), ''),
         COALESCE(p.notes, '')
  FROM persons p WHERE p.id = NEW.person_id;
END;

CREATE TRIGGER trg_events_fts_person_au AFTER UPDATE OF person_id, place ON events BEGIN
  DELETE FROM recherche_fts
  WHERE cible_type = 'personne' AND cible_id = OLD.person_id;
  INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
  SELECT 'personne', p.id, COALESCE(p.full_name, ''),
         COALESCE((SELECT group_concat(e.place, ' ') FROM events e
                   WHERE e.person_id = p.id AND e.place IS NOT NULL), ''),
         COALESCE(p.notes, '')
  FROM persons p WHERE p.id = OLD.person_id;
  DELETE FROM recherche_fts
  WHERE cible_type = 'personne' AND cible_id = NEW.person_id;
  INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
  SELECT 'personne', p.id, COALESCE(p.full_name, ''),
         COALESCE((SELECT group_concat(e.place, ' ') FROM events e
                   WHERE e.person_id = p.id AND e.place IS NOT NULL), ''),
         COALESCE(p.notes, '')
  FROM persons p WHERE p.id = NEW.person_id;
END;

CREATE TRIGGER trg_events_fts_person_ad AFTER DELETE ON events BEGIN
  DELETE FROM recherche_fts
  WHERE cible_type = 'personne' AND cible_id = OLD.person_id;
  INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
  SELECT 'personne', p.id, COALESCE(p.full_name, ''),
         COALESCE((SELECT group_concat(e.place, ' ') FROM events e
                   WHERE e.person_id = p.id AND e.place IS NOT NULL), ''),
         COALESCE(p.notes, '')
  FROM persons p WHERE p.id = OLD.person_id;
END;

CREATE TRIGGER trg_readings_fts_ai AFTER INSERT ON readings BEGIN
  INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
  VALUES (
    'citation', NEW.id,
    COALESCE(NEW.locator_value, NEW.locator_type, ''), '',
    COALESCE(NEW.transcription, '') || ' ' || COALESCE(NEW.translation, '') ||
    ' ' || COALESCE(NEW.observation, '')
  );
END;

CREATE TRIGGER trg_readings_fts_au AFTER UPDATE ON readings BEGIN
  DELETE FROM recherche_fts WHERE cible_type = 'citation' AND cible_id = OLD.id;
  INSERT INTO recherche_fts(cible_type, cible_id, titre, lieux, texte)
  VALUES (
    'citation', NEW.id,
    COALESCE(NEW.locator_value, NEW.locator_type, ''), '',
    COALESCE(NEW.transcription, '') || ' ' || COALESCE(NEW.translation, '') ||
    ' ' || COALESCE(NEW.observation, '')
  );
END;

CREATE TRIGGER trg_readings_fts_ad AFTER DELETE ON readings BEGIN
  DELETE FROM recherche_fts WHERE cible_type = 'citation' AND cible_id = OLD.id;
END;
