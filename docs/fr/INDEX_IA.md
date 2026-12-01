# Trouver dans le dépôt avec une IA

[English](../ai_index.md)

Le dépôt a environ 3 800 fichiers et un million de lignes. Deux commandes répondent à « où c'est » et « qui est dessus »
sans lire les fichiers. Elles lisent seulement.

## Où c'est : `scripts/ai_index.py`

```powershell
python -I scripts/ai_index.py find "pipeline not made yet" --path d3d12/
```

```powershell
python -I scripts/ai_index.py symbol LEONIDA_BATCH_HEAP_READS
```

| Commande | Répond |
| --- | --- |
| `find "mots"` | les passages, du meilleur au moins bon |
| `symbol NOM` | où une fonction, un type, une constante, un titre ou un réglage `LEONIDA_` est défini |
| `refs TEXTE` | toutes les lignes suivies qui contiennent ce texte exact |
| `outline CHEMIN` | ce que définit un fichier |

Chaque réponse est `chemin:ligne`. La première fois lit tout (environ 40 s et 130 Mo sur un PC Windows), ensuite seulement
ce qui a changé. L'index reste dans le dossier git et n'est jamais commité. C'est un indice : le C++ et le Rust sont
lus ligne par ligne, donc il manque des définitions. Lis les lignes avant de t'y fier.

Dans Claude Code, les mêmes quatre questions sont le serveur MCP `mandy-index` de [`.mcp.json`](../../.mcp.json) : Claude
Code demande avant de le lancer. Il faut `python` dans le `PATH`.

## Qui est dessus : `scripts/claims.py`

```powershell
python -I scripts/claims.py
```

```powershell
python -I scripts/claims.py --paths d3d12/crates/leonida-gpu/src/draw.rs
```

Elle lit l'issue de coordination et les PR ouvertes : réservations, réservations sans PR depuis trois jours, PR sans
réservation, trouvailles. Avec `--paths` ou `--words`, elle dit qui est déjà là, avant de commencer. Mets les chemins dans
ta réservation pour que les autres te voient :

```text
claiming: GPU-12 shorter batches [paths: d3d12/crates/leonida-gpu/src/draw.rs]
```
