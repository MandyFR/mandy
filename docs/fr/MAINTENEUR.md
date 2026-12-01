# Fusionner une PR

[English](../maintaining.md)

On fusionne quand **chaque ligne est vraie sur la tête exacte qu'on va fusionner**. Si une ligne n'est pas claire, on
laisse la PR ouverte et on dit laquelle.

## La liste

1. **Réservation** : faite par l'auteur de la PR, pour le même travail.
2. **État** : ni brouillon, ni conflit, ni changement demandé, aucune question sans réponse, chaque `Depends on:` fusionné.
3. **Périmètre** : `d3d12/` et ce qu'il lui faut, un seul sujet, pas déjà dans `main` ni dans une autre PR. On lit tout le diff.
4. **Rouge et vert par quelqu'un d'autre**, sur la tête actuelle fusionnée dans `main`. Un verdict sur une ancienne tête
   ne compte pas. La doc, une synchro avec Mandy ou un réglage n'ont pas de rouge : le verdict dit ce qui a été lu et quels
   tests passent.
5. **Voisins** : les tests de ce que la PR touche, comparés avec `main` seul. Aucun nouvel échec.
6. **CI** verte sur la tête, et dernière CI terminée de `main` verte.
7. **Run en jeu** si la PR peut changer ce que fait le jeu.
8. **Un deuxième mainteneur** si la PR est dans la liste plus bas.
9. **Pas la sienne.** Exceptions : réparer une régression qu'une fusion vient de causer, ou quelque chose d'important
   avec l'accord écrit d'un autre mainteneur. Les vérifications restent obligatoires.

Le contrôleur lit GitHub et dit ce qui manque des lignes 1, 2, 4, 6, 7 et 9, et les
chemins de l'ancien programme de la ligne 3. Il ne lit pas les questions des commentaires,
montre `Depends on:` sans le suivre, et ne regarde que la CI `CI` de `main`. Il ne fusionne rien :

```powershell
python -I scripts/pr_gate.py 12
```

Puis on fusionne la tête testée, avec un commit de fusion (12 et le SHA sont des exemples) :

```powershell
gh pr merge 12 -R MandyFR/mandy --merge --match-head-commit SHA_COMPLET
```

Une PR à la fois. On attend la CI de `main` avant la suivante si elle touche les mêmes fichiers.

## Ce que lit le contrôleur

- **Le verdict est une relecture GitHub.** *Approve* veut dire : la ligne 4, sur cette tête exacte. Écris les tests et le système dedans. *Request changes* bloque. Après un nouveau push, on approuve à nouveau.
- **Le run est un commentaire** avec `RUN`, la tête (9 caractères ou plus) et le résultat sur une ligne. Le contrôleur le
  montre seulement : c'est toi qui lis s'il est bon.

```text
RUN 0123456789 : 320 s dans le monde, 0 perte. Carte, pilote, système.
```

Après la fusion, on laisse une trace : tête, `main`, qui a vérifié, run, CI, IA utilisée.

## Le run en jeu

Pour `d3d12/` : 300 s ou plus dans le monde, zéro perte de carte, zéro plantage, sur la tête actuelle (900 s si ça touche la mémoire ou les files). [game_gate.md](../game_gate.md) le fait en
une commande.

- Doc, tests et outils n'en ont pas besoin. Le contrôleur ne regarde que les chemins : le reste est à ta charge.
- Si l'image peut changer, on regarde l'écran et on compare avec `main` sur la même scène. On ne publie pas de capture.
- Le premier démarrage à froid ne compte pas.
- Un run de plusieurs PR ensemble les valide toutes ; s'il échoue, on les sépare.
- Un gain de fps se mesure avec un seul programme et un interrupteur tourné ([measuring_fps.md](../measuring_fps.md)).

## Un deuxième mainteneur

L'accord d'un mainteneur autre que l'auteur ([CODEOWNERS](../../.github/CODEOWNERS) le demande) :

`.github/`, la CI, `AGENTS.md`, `CLAUDE.md`, `.claude/`, `CONTRIBUTING.md`, ce fichier et sa version anglaise,
`scripts/pr_gate.py`, la sécurité (bac à sable, réseau, authentification, installation), et tout ce qui affaiblit un
test ou un contrôle.

Jamais, quel que soit l'accord : données du jeu, clés, déchiffrement, contournement de protection, services en ligne.

## Quand c'est rouge

- **Sur la PR** : on ne fusionne pas. Si le rouge vient d'une vieille base, l'auteur fusionne `main`.
- **Sur `main`** : on arrête de fusionner, on donne le test, le commit et ce que dit le journal. Seule la PR qui répare
  passe, vérifiée par quelqu'un d'autre.
- **Une fusion a cassé** : on vérifie que c'est elle, puis on remet l'ancien comportement par interrupteur, ou on annule
  cette seule fusion, par une PR.

## Fermer une PR

Seulement avec une preuve et un lien : doublon, déjà dans `main`, remplacée, ou pas de réponse après le délai annoncé. Un
conflit seul n'est pas une raison. On ne ferme pas avec une question de l'auteur en attente.
