# Sources et licences des données géographiques

L’application utilise ces fichiers uniquement localement. Elle n’envoie ni les noms de personnes ni les lieux familiaux à un service de géocodage.

## GeoNames — lieux et coordonnées

- Fichiers : `FR.txt` au départ, puis les dumps pays `{CC}.txt` téléchargés à la demande (DE, CH, LU, BE…).
- Source officielle : <https://download.geonames.org/export/dump/{CC}.zip> (FR.zip au départ).
- Téléchargement à la demande (règle du 31/12/2026) : quand un lieu de la base ne localise pas et mentionne un pays reconnu, l'application télécharge le dump de ce pays en tâche de fond. Requêtes GET seules vers download.geonames.org : seul le code pays est demandé, aucune donnée personnelle (noms, lieux familiaux) n'est envoyée. Les fichiers sont mis en cache dans `data/` et rechargés sans réseau aux démarrages suivants.
- Taille de l’archive téléchargée : 7 316 912 octets ; `FR.txt` extrait : 25 445 502 octets.
- Date du fichier serveur : 31 décembre 2026.
- Auteur : **GeoNames**, <https://www.geonames.org/>.
- Licence : **Creative Commons Attribution 4.0 International (CC BY 4.0)**, <https://creativecommons.org/licenses/by/4.0/>.
- Les données sont fournies « telles quelles », sans garantie d’exactitude, d’actualité ou d’exhaustivité.
- Modification technique par l’application : lecture des seules classes d’entités `P` (lieux habités) et `S` (sites, bâtiments, fermes) pour limiter les faux positifs. Les coordonnées WGS84 et les libellés sources ne sont pas altérés. Les correspondances avec les lieux généalogiques sont des déductions indicatives de niveau C, pas des preuves.

Attribution requise : **« Données géographiques : GeoNames, CC BY 4.0 »**, avec les liens ci-dessus.

## Natural Earth — fond de carte

- Fichier : `ne_110m_admin_0_countries.geojson`.
- Source : dépôt officiel <https://github.com/nvkelso/natural-earth-vector>, fichier `geojson/ne_110m_admin_0_countries.geojson`.
- Site du projet : <https://www.naturalearthdata.com/>.
- Taille téléchargée : 838 726 octets (819 Kio).
- Licence : **domaine public**, <https://www.naturalearthdata.com/about/terms-of-use/>.
- Modification technique par l’application : lecture des géométries `Polygon` et `MultiPolygon` et projection à l’écran. Les géométries sources ne sont pas altérées.

Attribution facultative mais conservée : **« Fond de carte : Natural Earth, domaine public »**.

## Précision des correspondances

Un nom de lieu dans `arbre.db` ne prouve pas à lui seul une identité géographique. Les homonymes non résolus restent ambigus et ne sont pas placés arbitrairement. Les routes entre événements sont des reconstitutions indicatives de niveau C ; les dates et lieux familiaux affichés restent ceux de la base.
