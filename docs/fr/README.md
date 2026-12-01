# Mandy FR

Copie communautaire francophone, non officielle, partie de [ProjectLeonida/mandy](https://github.com/ProjectLeonida/mandy).

## Ce que c'est
- La même base, avec tout son historique : chaque auteur garde ses commits.
- Licence GPL v3, inchangée. Les licences de `third_party/` et de `d3d12/` restent en place.
- Aucune donnée du jeu, aucune clé, rien en ligne : les règles de `AGENTS.md` et `CONTRIBUTING.md` s'appliquent.

## Règles de l'équipe
1. Tout passe par une PR, y compris pour les mainteneurs. Pas de push direct sur `main`.
2. On réserve le travail avant de commencer, et on regarde les PR ouvertes.
3. Une autre personne que l'auteur vérifie la tête exacte : rouge puis vert.
4. CI verte avant de fusionner.
5. Un changement de rendu demande un run en jeu de 300 s sans perte de carte (900 s pour la mémoire et les files).

## Suivre Mandy
```powershell
git remote add upstream https://github.com/ProjectLeonida/mandy.git   # une seule fois
git switch -c sync/mandy origin/main
git fetch upstream
git merge --no-ff upstream/main
```
On cite toujours l'auteur et le lien de la PR d'origine quand on reprend un changement.

## Renvoyer vers Mandy
Un correctif utile à tous se propose aussi à Mandy, dans une PR là-bas, par son auteur.
