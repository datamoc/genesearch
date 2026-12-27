# NOTE — Capture HAR des endpoints Filae / Geneanet (à faire à la maison)

**Contexte** : pour construire les connecteurs complets d'`arbre-gpui` (recherche de
personnes, documents/actes, suggestions sur Filae et Geneanet), il me faut les
endpoints réels des sites, capturés depuis une session authentifiée. Cette note
descrit la manipulation à faire sur le PC fixe, dans Firefox.

**Durée estimée : 15–30 minutes.**

---

## 1. Préparer Firefox

1. Ouvrir Firefox sur le PC fixe.
2. Se connecter à **Filae** (filae.com) et à **Geneanet** (geneanet.org) dans des onglets.
3. Ouvrir les **outils de développement** : `F12`, puis onglet **Réseau** (Network).
   Laisser cet onglet ouvert pendant toute la capture.

## 2. Effectuer les actions à capturer

Dans l'onglet Réseau ouvert, faire successivement :

### Filae (onglet filae.com, connecté)
- [ ] Une **recherche de personne** (nom, prénom, éventuellement lieu)
- [ ] La **liste des personnes de votre arbre** (si accessible depuis votre compte)
- [ ] Ouvrir une **fiche avec une image d'acte** et **cliquer sur l'image**
      (pour capturer l'URL de téléchargement du document)
- [ ] La page **suggestions** (si votre abonnement l'affiche)

### Geneanet (onglet geneanet.org, connecté)
- [ ] Une recherche dans **fonds/individus**
- [ ] La page **compare/indices**, puis **cliquer sur un indice**
- [ ] **media/manager/deposits** (dépôts médias), puis **télécharger un document**
- [ ] **my-tree/operations/export** (page d'export — inutile de lancer l'export)

## 3. Exporter le HAR

1. Dans la liste des requêtes de l'onglet Réseau : **clic droit → « Tout enregistrer
   sous HAR »** (Save All As HAR).
2. Enregistrer sous : `C:\dev\genesearch\tmp\capture1.har`

## 4. Générer le digest (à m'envoyer)

Dans un terminal (Git Bash) :

```bash
python C:/dev/genesearch/tmp/har_digest.py C:/dev/genesearch/tmp/capture1.har --out C:/dev/genesearch/tmp/digest1.jsonl
```

Le script affiche un résumé à l'écran et écrit `digest1.jsonl`.

## 5. M'envoyer le digest

Me transmettre **uniquement** `C:\dev\genesearch\tmp\digest1.jsonl`
(chemin du fichier, ou son contenu collé dans la conversation).

> **Confidentialité** : le fichier `.har` brut contient vos **cookies de session**
> et des **données personnelles** de votre arbre. Gardez-le pour vous.
> Le script `har_digest.py` retire les en-têtes et cookies : seul le digest
> (URLs, statuts, corps JSON) est à partager. Relisez-le avant envoi et masquez
> ce qui vous gênerait.

---

## Repères techniques (pour mémoire)

- Script de digest : `C:\dev\genesearch\tmp\har_digest.py`
  (options : `--site filae|geneanet|all`, `--out fichier.jsonl`)
- Le digest contient, par requête : méthode, URL, statut HTTP, type MIME,
  postData (tronqué à 2000 caractères), corps de réponse JSON/texte (tronqué à 200 Ko).
- Si certains corps de réponse manquent dans le HAR (cache navigateur), ce n'est
  pas bloquant : les URLs et statuts suffisent souvent ; on pourra recapturer
  une action précise ensuite.
- Endpoint Filae déjà connu (pas besoin de le recapturer) :
  `GET https://www.filae.com/api2/tree/list/persons?gedcomId=<uuid>`
- Côté application, l'identité navigateur envoyée par les connecteurs est
  désormais **Firefox** (`connectors::BROWSER_USER_AGENT`, rv:162.0).

## Et ensuite ?

Dès réception du digest, je construis :
- **Phase 2b** : recherche, documents/actes et suggestions Filae ;
- **Phase 3** : Geneanet (session persistée, parsing indices/dépôts médias,
  recherche, génération .gw locale, comparaison par lot) ;
- **Phase 4** : câblage dans l'interface (vues enrichies + panneau des jobs).
