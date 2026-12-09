"""Les runtimes du lanceur : verifies, installes, importes (table dans tools/runtimes.json).

    python -I tools/runtimes.py verify [racine] [--json]
    python -I tools/runtimes.py install <composant> [racine]
    python -I tools/runtimes.py import <composant> <dossier> [racine]

La racine par defaut est le depot (le dossier qui contient tools/). Chaque composant a un dossier d'arrivee :
nvidia-sdk/DLSS, nvidia-sdk/Streamline, amd-sdk/FidelityFX, D3D12... Les fichiers sont cherches par leur nom sous ce
dossier, ce qui suit les layouts du depot sans les coder en dur. Rien n'est committe : les DLL se telechargent, avec
le SHA-256 epingle et la signature verifiee par l'installateur de chaque editeur.
"""
import hashlib
import io
import json
import os
import sys
import urllib.request
import zipfile

ICI = os.path.dirname(os.path.abspath(__file__))
TABLE = os.path.join(ICI, "runtimes.json")
DEPOT = os.path.dirname(ICI)

# Le dossier d'arrivee de chaque composant, dans le depot. Les composants tiers sont marques.
DEST = {
    "D3D12": "d3d12/D3D12",
    "DLSS": "d3d12/nvidia-sdk/DLSS",
    "DLSSRR": "d3d12/nvidia-sdk/DLSS",
    "DLSSINT8": "d3d12/dlss-int8",
    "Streamline": "d3d12/nvidia-sdk/Streamline",
    "MFG": "d3d12/mfg",
    "FSR": "d3d12/amd-sdk/FidelityFX",
    "SDL3": "d3d12",
}


def table():
    with open(TABLE, encoding="utf-8") as f:
        return json.load(f)


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def find(root, name):
    """Le premier fichier nomme `name` sous `root` (le layout du depot varie d'un composant a l'autre)."""
    for base, _dirs, files in os.walk(root):
        if name in files:
            return os.path.join(base, name)
    return None


def verify(root=None):
    root = root or DEPOT
    out = {}
    for name, comp in table().items():
        dest = os.path.join(root, DEST[name])
        files = []
        for f in comp["files"]:
            path = find(dest, os.path.basename(f["name"]))
            if not path:
                files.append({"name": f["name"], "state": "absent"})
            elif sha256(path) != f["sha256"]:
                files.append({"name": f["name"], "state": "modifie"})
            else:
                files.append({"name": f["name"], "state": "verifie"})
        states = [f["state"] for f in files]
        out[name] = {
            "label": comp["label"],
            "folder": DEST[name],
            "state": "absent" if all(s == "absent" for s in states) else
                     ("verifie" if all(s == "verifie" for s in states) else "incomplet"),
            "files": files,
        }
    return out


def install(name, root=None):
    """Telecharge l'archive du composant, verifie son SHA-256 et pose les fichiers dans leur dossier."""
    root = root or DEPOT
    comp = table()[name]
    dest = os.path.join(root, DEST[name])
    os.makedirs(dest, exist_ok=True)
    if comp["archive"]:
        body = urllib.request.urlopen(comp["archive"], timeout=120).read()
        got = hashlib.sha256(body).hexdigest()
        if got.lower() != comp["archive_sha256"].lower():
            raise SystemExit(f"{name}: archive SHA-256 {got}, attendu {comp['archive_sha256']}")
        z = zipfile.ZipFile(io.BytesIO(body))
        by_source = {f["source"].replace("\\", "/"): f for f in comp["files"]}
        for member in z.namelist():
            f = by_source.get(member)
            if f:
                data = z.read(member)
                if hashlib.sha256(data).hexdigest() != f["sha256"]:
                    raise SystemExit(f"{name}: {member} ne correspond pas a son SHA-256")
                out = os.path.join(dest, os.path.basename(f["name"]))
                with open(out, "wb") as w:
                    w.write(data)
                print("pose", out)
    else:
        for f in comp["files"]:
            url = comp["base"].rstrip("/") + "/" + f["source"]
            data = urllib.request.urlopen(url, timeout=120).read()
            if hashlib.sha256(data).hexdigest() != f["sha256"]:
                raise SystemExit(f"{name}: {f['name']} ne correspond pas a son SHA-256")
            out = os.path.join(dest, os.path.basename(f["name"]))
            with open(out, "wb") as w:
                w.write(data)
            print("pose", out)


def import_from(name, folder, root=None):
    """Copie les fichiers d'un dossier deja telecharge par le joueur, apres verification."""
    root = root or DEPOT
    comp = table()[name]
    dest = os.path.join(root, DEST[name])
    os.makedirs(dest, exist_ok=True)
    for f in comp["files"]:
        src = find(folder, os.path.basename(f["name"]))
        if not src:
            print("absent du dossier:", f["name"])
            continue
        if sha256(src) != f["sha256"]:
            print("SHA-256 different, non copie:", f["name"])
            continue
        out = os.path.join(dest, os.path.basename(f["name"]))
        with open(src, "rb") as r, open(out, "wb") as w:
            w.write(r.read())
        print("importe", out)


def main(argv):
    if len(argv) < 2 or argv[1] == "verify":
        root = argv[2] if len(argv) > 2 and not argv[2].startswith("--") else None
        result = verify(root)
        if "--json" in argv:
            print(json.dumps(result, ensure_ascii=False, indent=1))
            return 0
        for name, c in result.items():
            print(f"{name:<12} {c['state']:<10} {c['label']}")
            for f in c["files"]:
                if f["state"] != "verifie":
                    print(f"    {f['state']:<9} {f['name']}")
        return 0
    if argv[1] == "install" and len(argv) >= 3:
        install(argv[2], argv[3] if len(argv) > 3 else None)
        return 0
    if argv[1] == "import" and len(argv) >= 4:
        import_from(argv[2], argv[3], argv[4] if len(argv) > 4 else None)
        return 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    try:  # a redirected stdout is strict ANSI code page; write '?' for what it cannot encode
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError, OSError):
        pass
    sys.exit(main(sys.argv))
