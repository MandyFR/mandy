# Mandy FR

[English](../mandy_fr.md)

Copie communautaire francophone, non officielle, partie de [ProjectLeonida/mandy](https://github.com/ProjectLeonida/mandy).

## Ce que c'est

- La même base, avec tout son historique : chaque auteur garde ses commits.
- Licence GPL v3, inchangée. Les licences de `third_party/` et de `d3d12/` restent en place.
- Aucune donnée du jeu, aucune clé, rien en ligne : les règles de `AGENTS.md` et `CONTRIBUTING.md` s'appliquent.

## Ce qu'on fait

**Le programme Direct3D 12 du dossier `d3d12/`, et ce qu'il lui faut** (son lanceur, ses scripts, sa doc, la CI). Rien
d'autre. L'ancien programme C++ et sa couche Vulkan (`runtime/`), le traducteur SPIR-V et l'export des ressources
(`make_game.py`, `tools/rdna2spirv.py` et les outils du genre, `tests/semantic/`) restent comme ils viennent de Mandy : pas de
PR ici, sauf une synchro, on les envoie à Mandy. Un outil dont `d3d12/` ou son lanceur se sert est dans le périmètre.
Les pages de `docs/` qui en parlent sont gardées pour mémoire.

## Par où commencer

| Je veux | Je lis |
| --- | --- |
| Jouer | [JOUER.md](JOUER.md) |
| Proposer un changement | [CONTRIBUER.md](CONTRIBUER.md) |
| Relire ou fusionner | [MAINTENEUR.md](MAINTENEUR.md) |
| Travailler avec une IA | [OUTILS_IA.md](OUTILS_IA.md) |

## Les cinq règles

1. Tout passe par une PR, y compris pour les mainteneurs. Pas de push direct sur `main`.
2. On réserve le travail avant de commencer, et on regarde les PR ouvertes.
3. Une autre personne que l'auteur vérifie la tête exacte : rouge sur `main`, vert avec la PR.
4. La CI est verte avant de fusionner.
5. Un changement de rendu demande un run en jeu de 300 s sans perte de carte (900 s pour la mémoire et les files).

## Suivre Mandy

```powershell
git remote add upstream https://github.com/ProjectLeonida/mandy.git   # une seule fois
git config remote.upstream.pushurl PUSH_INTERDIT
git fetch origin; git fetch upstream
git switch -c sync/mandy origin/main
git merge --no-ff upstream/main
```

La synchronisation est une PR comme les autres, fusionnée avec un commit de fusion (jamais en squash, qui effacerait
les auteurs). Quand on reprend un changement seul, on garde son auteur (`git cherry-pick -x`) et le lien de sa PR.

## Renvoyer vers Mandy

Un correctif utile à tous se propose aussi à Mandy, dans une PR là-bas, par son auteur.
