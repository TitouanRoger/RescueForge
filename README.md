# RescueForge

[English](README.en.md)

Application Windows pour préparer et tenir à jour une **clé USB de dépannage multiboot** avec [Ventoy](https://www.ventoy.net), ou écrire un seul ISO avec [Rufus](https://rufus.ie). Un catalogue d'ISO (Linux, utilitaires de secours, antivirus, Windows…) est analysé en ligne : RescueForge télécharge, vérifie et installe les dernières versions sur la clé.

Écrit en Rust avec [egui](https://github.com/emilk/egui). Interface en français et en anglais (textes dans `lang/*.json`, une langue = un fichier, à déclarer dans `src/i18n.rs`).

![Fenêtre principale](docs/screenshots/main-fr.png)

## Fonctionnalités

- **Catalogue d'ISO à jour** : détection automatique de la dernière version de chaque outil (pages web, GitHub, liens « latest », Fido pour Windows), avec description et logo de chaque projet (récupéré sur son site officiel puis mis en cache).
- **Téléchargements fiables** : reprise après interruption, miroirs de secours, plusieurs flux en parallèle, limite de débit réglable.
- **Intégrité** : vérification SHA256 / MD5 et signatures GPG (RSA et Ed25519). La vérification des ISO déjà présents sur la clé produit un rapport détaillé.
- **Contrôle de l'état de la clé** : écrit des données aléatoires dans l'espace libre puis les relit pour détecter erreurs et fausses capacités, avec les débits mesurés.
- **Comparaison et synchronisation de deux clés** : liste les différences d'ISO et copie d'une clé vers l'autre (suppression des extras en option).
- **Estimation de l'espace** : l'espace restant après la sélection est affiché en direct.
- **Ajout d'ISO** : glisser-déposer dans la fenêtre ou menu *Clé USB › Ajouter des ISO depuis le PC…*.
- **Catalogue communautaire** : import d'outils depuis un catalogue distant (adresse réglable).
- **Surveillance des liens cassés** : contrôle hebdomadaire automatique, les outils concernés sont signalés dans la liste.
- **Ventoy** : installation et mise à jour, options avancées, génération, sauvegarde et restauration de `ventoy.json`.
- **Rufus** : installation de Rufus et écriture d'un ISO du catalogue ou du disque.
- **Gestionnaire d'ISO** : liste, taille, empreinte, suppression, test dans QEMU.
- **Catalogue modifiable** : éditeur intégré, assistant d'ajout, import et export JSON.
- **Réinitialisation de clé** : formatage complet via `diskpart`, avec contrôles de sécurité.
- **Confort** : recherche, filtre par catégorie, notification de fin, taille du texte réglable, mise à jour automatique de RescueForge (exe téléchargé depuis les releases GitHub, SHA256 vérifié).
- **Persistance Linux** : crée le fichier de persistance (image ext2 générée par RescueForge, sans WSL) d'une ISO live compatible et la déclare dans `ventoy.json`.
- **Écran de démarrage Ventoy** : image de fond, logos devant chaque ISO et noms lisibles, avec retour au menu par défaut.
- **Langues** : français, anglais, espagnol, allemand, italien, choisies selon la langue de Windows (réglable) ; un fichier JSON par langue dans `lang/`.
- **Thème clair ou sombre** et **mode portable** : un fichier `portable.txt` à côté de l'exe place réglages, catalogue et logos dans le dossier `data` voisin (case dans les réglages).
- **Ligne de commande** : contrôle des liens du catalogue, liste des versions, mise à jour, téléchargement, vérification et contrôle de la clé.

![Contrôle de l'état de la clé](docs/screenshots/health-fr.png)

## Installation

Depuis la page des [releases](https://github.com/TitouanRoger/RescueForge/releases) :

- `RescueForge-Setup.exe` : installeur (raccourcis, désinstallation) ;
- `RescueForge.exe` : exécutable portable.

Chaque fichier est accompagné de son empreinte `.sha256` pour vérifier le téléchargement. Les releases sont construites par GitHub Actions (`release.yml`) ; `ci.yml` lance les tests à chaque push sur `main` et sur les pull requests.

L'exécutable demande les droits administrateur, nécessaires à Ventoy, à Rufus et à la réinitialisation de clé.

> Exécuté en administrateur, Windows bloque le glisser-déposer depuis l'Explorateur (isolation des privilèges). Utilisez alors *Clé USB › Ajouter des ISO depuis le PC…*.

### winget et Scoop

```
winget install TitouanRoger.RescueForge
scoop install https://raw.githubusercontent.com/TitouanRoger/RescueForge/main/packaging/scoop/rescueforge.json
```

Les manifestes sont dans `packaging/` ; `packaging\update.ps1 -Version X.Y.Z` les remplit avec les empreintes de la release (pour winget, envoyer ensuite le dossier généré avec `wingetcreate submit` ou une pull request sur `microsoft/winget-pkgs`). Avec Scoop, l'exe tourne en mode portable : réglages dans le dossier persistant de l'application.

### Signature du code

`release.yml` signe `RescueForge.exe` et `RescueForge-Setup.exe` avec [SignPath](https://signpath.org) (gratuit pour les projets open source) dès que le secret `SIGNPATH_API_TOKEN` et la variable `SIGNPATH_ORGANIZATION_ID` sont définis dans le dépôt. Les configurations d'artefacts sont dans `.signpath/` (slugs `exe` et `installer`, projet `RescueForge`, politique `release-signing`). Sans ces réglages, les releases restent non signées.

## Compilation

1. Installez Rust depuis <https://rustup.rs> (chaîne `x86_64-pc-windows-msvc`) et les outils de génération Visual Studio (charge de travail *Développement Desktop en C++*).
2. Lancez `build.bat`, ou :

```
cargo build --release
```

L'exécutable se trouve dans `target\release\rescueforge.exe` (copié dans `dist\RescueForge.exe` par `build.bat`). Si [Inno Setup](https://jrsoftware.org/isinfo.php) (version 6 ou 7) est installé, `build.bat` génère aussi `dist\RescueForge-Setup.exe` à partir de `installer\RescueForge.iss`. En mode debug, `cargo run` se lance sans élévation.

## Ligne de commande

```
rescueforge --check-catalog [--catalog fichier.json] [--json rapport.json]
```

Contrôle les liens du catalogue puis quitte avec le code 1 si l'un d'eux est cassé. Un workflow GitHub Actions l'exécute chaque semaine.

Les autres commandes pilotent la clé sans interface (`--drive E:` ; sans cette option, l'unique clé Ventoy branchée est utilisée) :

```
rescueforge --list [--json versions.json]
rescueforge --update --drive E:
rescueforge --download ubuntu-lts,kali --drive E:
rescueforge --verify --drive E:
rescueforge --health [--full] --drive E:
```

Code de sortie 0 si tout a réussi, 1 en cas d'échec, 2 si la clé ou le catalogue est introuvable.

## Données et réglages

| Élément | Emplacement |
|---|---|
| Réglages | `%LOCALAPPDATA%\RescueForge\settings.json` |
| Catalogue personnalisé | `%LOCALAPPDATA%\RescueForge\catalog.user.json` |
| Liens cassés | `%LOCALAPPDATA%\RescueForge\linkcheck.json` |
| État des ISO sur la clé | `.rescueforge\state.json` à la racine de la clé |
| Persistance Linux | `ventoy\persistence\<outil>.dat` sur la clé |
| Thème de démarrage | `ventoy\theme\` sur la clé |

En mode portable, le dossier `data` à côté de l'exe remplace `%LOCALAPPDATA%\RescueForge`.

## Organisation du code

| Fichier | Rôle |
|---|---|
| `catalog.rs` | catalogue et résolution des versions, hash, signatures |
| `downloader.rs` | téléchargements reprenables, limite de débit |
| `gpgverify.rs` | signatures OpenPGP |
| `usb.rs`, `ventoy.rs`, `rufus.rs`, `wipe.rs` | clés USB, installation, réinitialisation |
| `health.rs`, `compare.rs` | contrôle de l'état et synchronisation de clés |
| `i18n.rs`, `lang/*.json` | langues : un fichier JSON par langue |
| `persistence.rs` | image ext2 de persistance (formatage maison) |
| `bootscreen.rs` | thème de démarrage Ventoy |
| `cli.rs` | ligne de commande |
| `icons.rs` | logos des outils, récupérés sur leur site et mis en cache |
| `engine.rs` | orchestration des tâches en arrière-plan |
| `app.rs`, `rufus_tab.rs`, `dialogs.rs`, `theme.rs` | interface |

## Licence

[MIT](LICENSE)
