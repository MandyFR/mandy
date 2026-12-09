# Vague UI/UX du lanceur — audit et plan

Branche : `moon/ui-ux-launcher` (depuis beta `d8b844c2e3`), worktree `E:\leonida-work\wt-ui-ux`.
Capture de référence : page « Jouer », 09/12.

## Ce que montre la capture

- Rail de gauche : `Mandy / Lanceur`, pages (Jouer, Réglages, Commandes, Mods, Sauvegardes, Outils, Nouveautés
  [68], Aide, À propos), et en bas la pastille de version beta + carte + pilote.
- Contenu : carte « Jouer » (titre, sous-titre, bouton JOUE, « Prêt », chemin, options, « Enregistré dans le
  menu F1 » + bouton), carte « Mises à jour » (état, dernière vérification, bouton Vérifier).
- Rangée de 4 boutons (diagnostic, copier mes infos, copier pour un rapport, enregistrer les journaux).
- Un grand panneau noir vide sous cette rangée.
- Une modale « Mandy mis à jour : 68 changements » avec deux boutons.

## Problèmes, par priorité

### P0 — lisibilité et correction

1. **Bouton tronqué** : « Enregistrer les journaux pour un rapport d… ». Un libellé court (« Enregistrer les
   journaux ») et le reste en infobulle. Un libellé qui se coupe est un défaut, pas une contrainte de place.
2. **Panneau noir vide** : il occupe un tiers de la hauteur sans rien dire. Soit il a un contenu (journal), soit il
   montre un état vide explicite (« Aucun journal pour l'instant ; les journaux apparaissent après un lancement »),
   soit il disparaît quand il n'a rien.
3. **Modale de mise à jour** : châssis en français, contenu en anglais (« Beta: the D3D12 layer no longer takes
   command allocators anew every 30 seconds… »), et elle masque la page. Un titre court, une ligne traduite, un lien
   « Voir les nouveautés » — le texte long va dans la page Nouveautés.
4. **Bas du rail** : `beta d8b844c2e`, `RTX 4060 · 621.47` et « Non officiel : lance votre propre copie » sont en
   corps 8-9 et se lisent mal. C'est l'information de support la plus utile (version + carte + pilote) : elle doit
   être lisible d'un coup d'œil.

### P1 — hiérarchie

5. **Carte « Jouer »** : le titre de la page et celui de la carte se répètent. Une accroche, puis l'état.
6. **Bloc état** : chemin, options et « Enregistré dans le menu F1 » sont des lignes collées de tailles
   différentes. Une liste de définitions (libellé discret / valeur) se lit deux fois plus vite.
7. **Carte « Mises à jour »** : une carte entière pour une ligne. Une barre d'état compacte suffit, avec le bouton
   Vérifier.

### P2 — cohérence et espace

8. **Hauteur** : le contenu s'arrête à mi-fenêtre, tout le bas est vide (hors modale). La page doit se répartir ou
   se centrer.
9. **Pastille beta** minuscule à côté d'un badge « 68 » très visible : hiérarchie inversée.
10. **Corps de texte à 9** pour les options et les chemins : passer à 10 pour le texte lu, garder 9 pour les
    annotations.

## Les huit états (référence : aiuxplayground.com/guides/ai-feature-launch-states)

Le guide « The Eight States Every AI Feature Needs Before Launch » s'applique tel quel à un lanceur : entre le
clic sur JOUER et le retour au bureau, l'écran passe par plusieurs états, et c'est là que la confiance se gagne.
Inventaire fait sur le lanceur :

| État | Ce que le lanceur fait | Ce qui manque |
|---|---|---|
| **Empty** | dossier de jeu et options affichés, bouton JOUER, message si le dossier manque | rien de bloquant ; l'état vide du journal est fait (lot 1) |
| **Thinking** | le journal s'ouvre et reçoit les lignes du script | pas d'étape en clair (« compilation des shaders… »), pas d'heure de départ, pas de Stop visible à côté du journal |
| **Streaming** | le journal défile ligne à ligne | le défilement forçait le retour en bas (corrigé : on ne suit plus si le lecteur est remonté) |
| **Partial** | un run qui plante affiche « Le jeu s'est fermé juste après le lancement… » | pas de compte rendu « ce qui a marché / ce qui a échoué » quand une étape du script échoue |
| **Error** | code d'arrêt, message, renvoi vers le mode diagnostic | une seule action de reprise évidente à côté du message (le renvoi est dans le texte) |
| **Refusal** | DLSS grisé sur AMD, options retirées par `settings_rules` | dire **pourquoi** à côté de l'option grisée, pas seulement la griser |
| **Handoff** | « Copier mes infos » + « Enregistrer les journaux » portent commit, carte, pilote, options | bon état ; c'est le point fort du lanceur |
| **Limits** | avertissements VRAM/commit (8 Go, `LEONIDA_LOW_COMMIT`) | pas de notion de quota ; l'avertissement VRAM existe déjà |

Deux corrections viennent de ce guide et sont dans le lot 1/2 : l'état vide explicite du journal, et le défilement
qui ne ramène plus le lecteur en bas.

## Plan en trois lots

| Lot | Contenu | Fichiers |
|---|---|---|
| 1 | P0 : libellé du bouton, état vide du panneau, modale de mise à jour, lisibilité du bas de rail | `tools/leonida_launcher.py` (thème + page Jouer + dialogues) |
| 2 | P1 : accroche unique, bloc état en liste, carte Mises à jour compacte | même fichier, page Jouer |
| 3 | P2 : répartition verticale, tailles de texte, puis audit des pages Réglages / Outils / Commandes avec captures | même fichier |

Règles : launcher seulement, pas de changement de comportement, `tests/test_leonida_launcher.py` et
`tests/test_win_launchers.py` verts après chaque lot, capture avant/après pour chaque page touchée, et la branche
reste à moi (elle ne part pas sur beta sans revue).

## Hors lot

- Le changement de langue du changelog (le contenu vient du dépôt) : à traiter côté données, pas UI.
- Le gestionnaire de runtimes de VODKA (lot 4 du portage) : autre chantier, branche de portage.
