# Le parcours de Selphy Tirage

Demande de l'utilisateur : améliorer tout le flow, de la première ouverture à la calibration puis aux impressions.
« Tout pensé pour qu'il ne soit jamais perdu », « diminuer l'effet tableau de bord d'Airbus A380 », « un flow plus
explicatif, qui accompagne mieux, qui décrit bien ce qu'il se passe et surtout : ce qu'il faut faire ».

Ce document fixe la composition. Les mots exacts et les détails restent à soigner à l'implémentation.

## Principes

1. **Une seule chose à faire à la fois.** Chaque écran dit où on en est, ce qui se passe, et ce qu'il faut faire. Une
   seule action principale (la touche bleue), et jamais deux touches bleues à l'écran.
2. **On n'expose que ce qui sert maintenant.** Tout réglage rare est replié ou reporté à l'étape où il a du sens.
3. **On parle photo, pas technique.** Pas de « spool », « PPD », « LUT », « fond perdu » sans explication, et « calibrage », jamais « preset », à
   l'écran comme sur la mire (le code garde `Preset`). On dit ce que l'utilisateur va tenir en main.
4. **Coût annoncé.** Chaque impression consomme une feuille et dure environ une minute : on le dit avant le clic.
5. **Ce que l'écran montre est ce qui s'imprime, et la touche le dit.** À l'étape Imprimer, le menu des calibrages décide de l'aperçu ET du tirage (la case de l'en-tête montre seulement la différence),
   et la touche nomme la version : « Imprimer calibré », « Imprimer non calibré ». Dans l'assistant, l'app fixe seule ce qu'elle montre et le dit
   en une phrase au-dessus de l'aperçu.
6. **On ne cache pas les états.** Imprimante absente, cartouche pas Postcard, impression en cours, erreur : une phrase qui
   dit quoi faire, là où le regard se pose, pas seulement une lampe. « Imprimer » désactivé doit dire pourquoi.
7. **Toujours une sortie.** Retour possible à chaque étape, passer une étape est permis, rien n'est perdu.

## Imprimantes

CP800 à CP1500 : le modèle branché est reconnu par son identifiant USB et retenu dans les réglages. Il décide du PPD, généré à la première rencontre, et de la famille de backend (`canonselphy` pour CP800, CP810, CP900, `canonselphyneo` pour les autres). La feuille vient toujours du PPD : 1232 × 1808 pour la première famille, 1248 × 1872 pour la seconde. Seule la seconde sait donner l'état et la cartouche.

## Les pilotes

Un utilisateur n'a rien à compiler : l'app télécharge les pilotes déjà compilés (2 Mo, empreinte vérifiée), publiés à part sous `drivers-5.3.5` avec leurs sources. Le compilateur n'a jamais à être sur son Mac. Une installation d'avant, compilée sur place, continue de marcher telle quelle.

## L'aperçu est du papier

Le noir d'un tirage n'est pas celui d'un écran. Sur la feuille, l'aperçu garde son blanc et remonte son noir à celui du papier (L* 14,5 par rapport au blanc, mesuré sur une CP1200), avec ou sans calibrage et dans l'assistant : c'est ce qui rend comparables l'écran et la mire. Cela ne change que l'aperçu, jamais le tirage.

## Structure de la fenêtre

**En-tête, sur une seule ligne, toujours visible après l'installation :**
- à gauche : le fil **Calibrer · Imprimer**, sans chiffres, qui dit où on est et permet d'y aller ; la seule numérotation de l'assistant est son « Étape 2 sur 5 » ;
- au milieu : l'état de l'imprimante, en mots ;
- à droite, à l'étape Imprimer seulement : la case bleue **Aperçu sans calibrage**, puis la touche d'impression.

La case change l'aperçu seulement, pour voir son image si elle n'avait pas été calibrée ; le tirage suit le menu et la touche d'impression le dit. Imprimer sans calibrage, c'est choisir « Non calibré » dans le menu (l'ancien « Sans correction ») : la case n'a alors rien à montrer, elle est inactive. Sur le réglage type, la touche dit « Imprimer avec le réglage type » :
cette photo n'a pas de mire de calibrage derrière elle, « calibré » serait faux.

**Au centre : l'aperçu**, grand. Il respire. **À droite : un panneau plus étroit qui guide**, et dont le contenu dépend de l'étape.
En bas de l'aperçu, à l'étape Imprimer seulement : la bande d'images.

## Première ouverture

Écran de bienvenue, sans en-tête d'étapes. Le titre, une phrase qui dit à quoi sert l'app et ce qu'on y gagne (« tes tirages
ressembleront à tes photos »), puis une liste de trois étapes qui se cochent, avec une seule action active :
1. **Installer les pilotes** : ce que c'est, sans mot de passe, quelques minutes, le disque et le réseau utilisés. Progression en mots.
2. **Brancher l'imprimante** : USB, allumée. Se coche toute seule. Dire où est le câble si elle n'est pas vue. On peut continuer sans.
3. **Calibrer** : pourquoi, combien de temps (environ 5 minutes et 2 feuilles), touche « Commencer ». Lien discret : « Passer, imprimer tout de suite ».

La bienvenue revient tant que l'utilisateur n'a ni calibré ni passé (état `onboarded` à persister dans `Settings`, `serde(default)`).
Déposer une image à tout moment est accepté : elle attend, et l'app dit qu'elle l'a bien reçue.

⚠️ Un utilisateur qui découvre l'app n'a pas la même imprimante que l'auteur. Le **« Réglage type »** (`Preset.starter`, migré des anciens `settings.json` et de ses anciens noms « Calibrage validé » et « Calibrage de départ » s'il n'a pas été renommé)
ne sert qu'à « Passer, imprimer tout de suite », et une phrase unique l'explique : « Un réglage type, mesuré sur une CP1300 : ça rapproche, sans garantir. » Il n'est pas supprimable, il est renommable. « Non calibré » reste intact.
Un `Settings` neuf ne porte aucun décalage (0, 0) ; un `settings.json` existant garde le sien. `--spool` rejoue le décalage du Python, pour rester comparable.

**La calibration part de neutre.** Sans calibrage à soi, l'assistant règle un calibrage parti de zéro (`App::working`, curseurs au centre, mire neutre), créé une seule fois sous le nom « Mon imprimante » : au premier réglage, ou à la fin s'il n'y en a pas eu. Il s'édite ensuite sur place, même redevenu intact : une session, un calibrage.
Qui a déjà son calibrage repart de celui-ci. La touche « + » crée un calibrage parti de zéro et ouvre l'assistant à son nom ; le crayon, à côté, rouvre l'assistant sur le calibrage choisi, réglages gardés (touche inactive sur le réglage type et « Non calibré »). `factory` dit seulement que la courbe d'un preset part de celle de l'auteur : seuls le réglage type et les copies d'anciens fichiers l'ont.

## Étape 1, Calibrer : un assistant en 5 temps

Un panneau, une consigne, un « Suivant » et un « Retour », un repère « Étape 2 sur 5 » :

0. **Nommer.** Un calibrage neuf se nomme d'abord, nom proposé et sélectionné ; « Retour » y renonce tant qu'il est intact. Le nom sert de numéro de série : imprimé en tête de la mire pour trier ses feuilles, il est unique (un doublon est refusé) et figé dès la première feuille ou la sortie de l'assistant. Il n'y a pas de renommage. Une réédition saute cette étape.
1. **Imprimer la mire.** Pourquoi : voir ce que ton imprimante fait vraiment. Vérifier la cartouche Postcard. Coût : une feuille, une
   minute. Touche bleue : « Imprimer la mire ». Quand c'est fini, l'app le dit et passe à la suite, ou propose « Je l'ai déjà ». La mire part sans correction et sans décalage. L'aperçu n'annonce aucun résultat : « La mire que tu vas imprimer. »
2. **Mesurer les bords.** Chaque règle porte son côté en toutes lettres, une graduation tous les 0,5 mm de −4 à +4 et un numéro signé par millimètre, en retrait et relié à son trait :
   tous restent lisibles, même ceux dont le trait est coupé. Le 0 est le bord théorique, le positif entre dans le papier. Le panneau dessine deux exemples de lecture : le bord sur un grand trait (« tape −1 »), et sur le petit trait entre deux chiffres (« tape −0,5 »). « Un petit trait vaut un demi-millimètre. »
   Les champs démarrent vides ; sans mesure, on le dit et on garde les réglages de bords actuels. Le calcul se fait seul, seulement si les quatre valeurs tiennent : chacune dans −4…+4, et G + D, H + B à moins de 2 mm de 0. Sinon une phrase dit quel côté vérifier et le décalage n'est pas appliqué.
   Une fois cohérentes : « Tes 4 mesures sont cohérentes. Ton imprimante décale de … . Tes tirages seront recalés ; la vérification le confirmera. » Ce verdict vit au-dessus des touches, toujours en vue. On ne dit pas « C'est corrigé » avant l'impression. Réglages fins repliés sous « Ajuster à la main ».
3. **Copier son papier à l'écran.** L'information dont tout dépend reste en vue à chaque sous-étape : « Reproduis à l'écran ce que tu vois sur ton papier », défauts compris, sans chercher à corriger soi-même : c'est l'app qui compense ensuite. Une question à la fois, en cinq sous-étapes parcourues par « Suivant » : **Luminosité → Clairs → Moyens → Foncés → Noir**, avec « Couleurs, 2 sur 5 » et des pastilles cliquables, cochées quand on y a touché. « Retour » recule d'une sous-étape.
   L'aperçu reste la mire : neutre tant que rien n'est réglé (« La mire, neutre… »), puis « L'écran imite ta première feuille, avec tes réglages. » Luminosité d'abord : compare la clarté, pas la teinte, à la lumière du jour ou sous une lampe blanche. Puis chaque zone pose sa question, nomme ses cases (5 à 25, 35 à 65, 75 à 95 ; poids triangulaire centré sur 15, 50 et 85 %, pour que les voisins suivent) et donne ses trois curseurs. Une ligne traduit les teintes : violet, orange, olive. « Suivant » suffit quand il n'y a rien à corriger.
   Noir : « Le plus dur à juger. » La dernière sous-étape dit quand s'arrêter (« quand c'est proche à un mètre, c'est bon ») et replie le « Réglage gris par gris » (la grille de 21 paliers et la courbe). Sans aucun réglage, le calibrage reste à zéro, et l'écran de fin dit « tu n'as rien changé ».
4. **Vérifier.** La mire sort cette fois recalée et corrigée, et c'est la preuve. Le critère vient avant la question : « Tiens la feuille à côté de l'écran. Les gris doivent paraître neutres. Une légère teinte peut rester dans le noir. », « Toutes les règles devraient maintenant indiquer environ 0 », puis « Elle ressemble à l'écran ? » : « C'est bon » (touche bleue), « Ajuster encore », ou le lien vers les bords.
   « Ajuster encore » revient à la Luminosité, réglages gardés, et dit bien en vue à quoi comparer : « Reprends ta PREMIÈRE feuille, celle sans correction : c'est elle que l'écran imite, pas celle que tu viens d'imprimer. » « Passer » reste possible, et l'écran de fin dit qu'aucune vérification n'a été faite.

**La fin** : l'utilisateur repart toujours avec son calibrage. Si rien n'a été créé, « Mon imprimante » naît ici, à zéro. L'écran dit ce qui a été enregistré (couleurs, bords), sous quel nom,
et dit la suite. C'est aussi l'état qu'on retrouve d'un clic sur « Calibrer », sans être forcé de tout refaire.

Le haut du panneau porte le menu des calibrages (seuls les calibrages à soi s'y choisissent), le crayon, le « + », et « Remettre à zéro », confirmé par un second clic. Le menu a la largeur du champ. Sur chaque ligne, au survol : corbeille pour supprimer, confirmée par un second clic ; quitter la ligne annule. Les repères sont cliquables.

Partout, un double clic sur un curseur le remet au neutre ; un appui sur le capuchon ne le déplace pas. Les champs de saisie sont à plat : le relief reste aux touches, aux sélecteurs et aux rails.

## Étape 2, Imprimer

Sans image : l'aperçu est une grande zone de dépôt, « Glisse tes photos ici, ou clique pour choisir ».

**Réglages par image.** À son lancement, l'app reprend les derniers réglages communs et ses interrupteurs ; ils s'appliquent à toutes les images de la session. Chaque partie (Calibrage, Cadrage, Marges, Fond) porte sur la ligne de son titre la case bleue « À toutes les images ». Cochée, ce qu'on y règle vaut pour toutes, et la cocher applique à toutes la valeur affichée. Décochée, ce qu'on y règle ne vaut que pour l'image sélectionnée, le temps de la session ; les autres gardent la leur, et la série imprime chacune avec ses réglages.

Le panneau reste muet : ses parties sont séparées par des filets, et chaque explication s'ouvre au survol du « ? » à côté de son titre. Ne reste écrit que ce qui demande d'agir ou se passe en ce moment (imprimante absente, tirage en cours, tirage sorti).

Le panneau, dans l'ordre :
0. **Impression** : ce qui va sortir, dit par son « ? », et « Imprimer les N photos ».
1. **Calibrage** : le menu ; son « ? » dit ce que ça change ; Le menu, le crayon et le « + » sont les mêmes que dans l'assistant. Sur le réglage type, « Calibrer mon imprimante » reste proposé après le premier tirage.
2. **Cadrage** : « Remplir la feuille » ou « Photo entière » ; son « ? » dit que remplir coupe les bords, et que la photo entière laisse voir le fond si les proportions diffèrent.
3. **Marges** : le curseur « Les quatre côtés », qui les remet à la même valeur ; le fond perdu est expliqué par le « ? ». Chaque côté se règle dans sa bulle sur l'aperçu : hors du format, une queue sur le bord du papier, une ombre douce, la valeur à taper. Une marge tapée passe en mode par côté ; le curseur repasse en mode unifié.
4. **Fond** : blanc ou noir, avec sa propre case.

Plusieurs photos : « Imprimer les N photos » lance une feuille par photo, l'une après l'autre, avec « Photo 2 sur 5 : le magenta… » et « Arrêter après cette feuille ».

Avant le clic : dire ce qui va sortir (« ma_photo, calibré avec « Mon imprimante », feuille Postcard, une feuille, environ une minute »), et pour une photo en paysage : « La feuille sort en hauteur : ta photo y est tournée, c'est normal ».
Pendant : une progression en mots, dans la langue de l'utilisateur (« Le jaune… le magenta… le cyan… le vernis… ») avec ce qui reste à faire : ne pas toucher à la feuille
tant qu'elle n'est pas sortie (elle passe quatre fois).
Après : « C'est imprimé. » et une suite logique (photo suivante s'il y en a, ou en déposer d'autres) ; la phrase disparaît dès qu'on change de vue, de photo, de calibrage ou de cadrage. Le résumé a une hauteur réservée : une phrase de plus ne décale pas le panneau. En cas d'erreur : ce qui s'est passé et quoi faire, en clair.

Plusieurs images : l'impression porte sur celle sélectionnée ; le dire. Ne pas inventer d'impression par lot.

## Ce qui ne bouge pas

La chaîne d'image et les chiffres : `src/engine.rs` (table, composition, raster), les couleurs et la géométrie des règles de `src/mire.rs` (gris, primaires, aplats, qui partent à l'imprimante ; ses mots et la taille des numéros peuvent bouger), `src/loader.rs`, le spool et le cache des aperçus. Le réglage type doit rester identique
au Python (`--lut`, `--spool … --sheet`). Toute touche garde la hauteur de la touche Imprimer (40 pt) : décision de l'utilisateur. Seules les pastilles de suppression sur la bande d'images
font exception. Les composants restent ceux de `ui/ds/` (capuchons, rails, onglets), en thème blanc.
