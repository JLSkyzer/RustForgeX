"""Releve les classes visees par des mixins dans les JAR d'une instance, JAR imbriques compris.

Usage : python relever_mixins.py <dossier mods> <sortie.json> [--client]

La cible est lue dans l'annotation `@Mixin` de chaque classe declaree par une configuration
(`value` et `targets`) ; les listes `mixins` et `server` sont lues, et `client` avec
`--client`. La sortie associe chaque classe visee aux « jar | mixin » qui la visent. Un
greffon de mixins peut en ajouter ou en retirer a l'execution : ce releve ne le voit pas, et
ne voit aucun transformateur qui n'est pas un mixin. Aucun JAR n'est modifie.
"""
import io
import json
import re
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

LOT = 150


def declares(zf, etiquette, cotes, sortie):
    """Ajoute a `sortie` (etiquette, mixin, octets) pour chaque mixin declare du JAR."""
    noms = set(zf.namelist())
    for nom in noms:
        if nom.startswith('META-INF/jarjar/') and nom.endswith('.jar'):
            with zipfile.ZipFile(io.BytesIO(zf.read(nom))) as imbrique:
                declares(imbrique, etiquette + '!' + nom.rsplit('/', 1)[-1], cotes, sortie)
        if not (nom.endswith('.json') and 'mixin' in nom.lower() and '/' not in nom):
            continue
        try:
            config = json.loads(zf.read(nom).decode('utf-8-sig'))
            paquet = config.get('package', '').replace('.', '/')
        except (ValueError, AttributeError):
            continue
        for cote in cotes:
            for mixin in config.get(cote, []):
                entree = f"{paquet}/{mixin.replace('.', '/')}.class"
                if entree in noms:
                    sortie.append((etiquette, mixin, zf.read(entree)))


def cibles(texte):
    """Classes nommees par l'annotation `@Mixin` d'une sortie `javap -v` d'une seule classe."""
    fin = texte[texte.rfind('\n}'):]
    debut = fin.find('org.spongepowered.asm.mixin.Mixin(')
    if debut < 0:
        return []
    arret = fin.find('\n      )', debut)
    bloc = fin[debut:arret]
    trouves = [n.replace('/', '.') for n in re.findall(r'class L([\w/$]+);', bloc)]
    chaines = re.search(r'targets=\[(.*?)\]', bloc, re.S)
    if chaines:
        trouves += [s.strip('L;').replace('/', '.')
                    for s in re.findall(r'"([\w./$;]+)"', chaines.group(1))]
    return trouves


def main():
    mods = Path(sys.argv[1])
    cotes = ['mixins', 'server'] + (['client'] if '--client' in sys.argv else [])
    mixins = []
    for jar in sorted(mods.glob('*.jar')):
        try:
            with zipfile.ZipFile(jar) as zf:
                declares(zf, jar.name, cotes, mixins)
        except zipfile.BadZipFile:
            print(f"illisible : {jar.name}", file=sys.stderr)
    releve = {}
    sans_cible = 0
    with tempfile.TemporaryDirectory() as dossier:
        for depart in range(0, len(mixins), LOT):
            lot = mixins[depart:depart + LOT]
            fichiers = []
            for i, (_, _, octets) in enumerate(lot):
                fichier = Path(dossier) / f'm{depart + i}.class'
                fichier.write_bytes(octets)
                fichiers.append(str(fichier))
            texte = subprocess.run(['javap', '-v', '-p', *fichiers], capture_output=True,
                                   text=True, errors='replace').stdout
            blocs = [b for b in re.split(r'(?m)^Classfile ', texte) if b.strip()]
            if len(blocs) != len(lot):
                raise SystemExit(f"javap a rendu {len(blocs)} classes pour {len(lot)}")
            for (etiquette, mixin, _), bloc in zip(lot, blocs):
                visees = cibles(bloc)
                sans_cible += not visees
                for classe in visees:
                    releve.setdefault(classe, []).append(f'{etiquette} | {mixin}')
    Path(sys.argv[2]).write_text(json.dumps(releve, indent=1, sort_keys=True), encoding='utf-8')
    print(f"{len(mixins)} mixins lus, {len(releve)} classes visees, {sans_cible} sans cible lue")


if __name__ == '__main__':
    main()
