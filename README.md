# Selphy Tirage

Imprime tes photos sur une Canon SELPHY depuis un Mac, en USB, et calibre ton imprimante pour que les tirages ressemblent à ce que tu vois à l'écran.

![L'étape d'impression](docs/screens/impression.png)

- **Calibration guidée** : tu imprimes une mire, tu mesures ses bords, tu reproduis à l'écran ce que tu vois sur le papier. L'app recale l'image et compense les couleurs.
- **Marges au millimètre**, côté par côté, fond blanc ou noir, photo entière ou feuille remplie.
- **Réglages pour toute la série, ou image par image.**
- **Plusieurs calibrages**, un par imprimante ou par papier. Leur nom est imprimé sur la mire, pour les retrouver.
- **En français, en anglais et en japonais**, au choix en haut de la fenêtre : l'app prend d'abord la langue du système.
- **Un guide de la finition** : brillant ou grain, cela se règle sur l'imprimante, et l'app montre où, sur une réplique animée de son écran.
- **Rien à configurer côté système** : ni mot de passe administrateur, ni file d'impression.

| | |
|---|---|
| ![Les bords](docs/screens/bords.png) | ![Les couleurs](docs/screens/couleurs.png) |

## Imprimantes

| Modèle | État |
|---|---|
| CP1300 | Testée sur une vraie imprimante |
| CP800, CP810, CP820, CP900, CP910, CP1000, CP1200, CP1500 | Prises en charge par les pilotes, pas encore testées sur le papier |

Format Postcard (100 × 148 mm) uniquement. Un retour sur l'un de ces modèles est le bienvenu.

## Installation

Il faut un Mac Apple Silicon et macOS 13 ou plus récent.

1. Télécharge `SelphyTirage-…-macos-arm64.zip` dans les [versions](https://github.com/5e1y/selphy-tirage/releases/latest), décompresse-le et glisse l'app dans Applications.
2. Ouvre-la. L'app est signée et notarisée par Apple : macOS demande seulement de confirmer l'ouverture d'une app téléchargée.
3. L'écran d'accueil installe les pilotes en un clic : quelques secondes, sans mot de passe, et rien d'autre à installer.

![La première ouverture](docs/screens/bienvenue.png)

## Mises à jour

L'app regarde au lancement, puis toutes les 6 heures, si une version plus récente est publiée ici. Si oui, un lien apparaît dans l'en-tête ; rien ne s'installe sans ton clic. L'archive est vérifiée par son empreinte SHA-256 et sa signature, qui doit venir du même développeur, avant de remplacer l'app. En dehors du téléchargement des pilotes, c'est le seul échange réseau, et l'app n'envoie aucune donnée.

## Tes données

Réglages et pilotes vivent dans `~/Library/SelphyTirage`. Pour tout enlever : supprime ce dossier et l'app.

## Construire depuis les sources

Il faut Rust et les outils de ligne de commande d'Apple. Cela ne concerne que le développement : l'app téléchargée n'en a pas besoin.

```bash
./build-app.sh
```

L'app sort à côté du dossier du dépôt. `scripts/release.sh` prépare une version signée et notarisée dans `dist/` : il lui faut un certificat Developer ID et un profil `notarytool`. `scripts/build-drivers.sh` construit les pilotes. `docs/parcours.md` décrit le parcours et ses raisons.

## Licences

GPL-3.0-or-later. Le design system (`ui/ds`) et le capuchon (`vendor/oni-keycap`) viennent d'[Open Negative Initiative](https://github.com/5e1y/open-negative-initiative-rs). Les polices Inter et Enriqueta sont sous licence OFL, les icônes Trinil sous licence MIT (`ui/icons/LICENSE`).

[Gutenprint](https://gimp-print.sourceforge.io) et selphy_print, qui font le lien avec l'imprimante, ne sont pas dans l'app : elle les télécharge, déjà compilés, depuis les [versions de ce dépôt](https://github.com/5e1y/selphy-tirage/releases/tag/drivers-5.3.5), où se trouvent aussi leurs sources.

Ce projet n'est ni affilié à Canon ni soutenu par Canon. SELPHY est une marque de Canon.
