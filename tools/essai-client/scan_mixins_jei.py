"""Repere, dans les JAR d'une instance, les mixins qui visent des classes d'un mod donne.

Usage : python scan_mixins_jei.py <dossier mods> [prefixe de package, defaut mezz/jei]

Un mixin dont la cible change entre deux versions du mod vise (ici JEI) fait planter le
chargement quand sa signature ne correspond plus. Ce releve ne juge rien : il liste les
mixins a surveiller. Aucun JAR n'est modifie.
"""
import json
import sys
import zipfile
from pathlib import Path


def mixin_configs(zf):
    """Noms des fichiers de configuration de mixins d'un JAR."""
    return [n for n in zf.namelist()
            if n.endswith('.json') and 'mixin' in n.lower() and '/' not in n]


def main():
    mods = Path(sys.argv[1])
    prefix = sys.argv[2] if len(sys.argv) > 2 else 'mezz/jei'
    # Un mixin peut nommer sa cible avec des barres (`mezz/jei/...`, descripteurs) ou des
    # points (`@Mixin(targets = "mezz.jei...")`) : les deux formes comptent.
    needles = [prefix.replace('.', '/').encode(), prefix.replace('/', '.').encode()]
    found = []
    for jar in sorted(mods.glob('*.jar')):
        try:
            zf = zipfile.ZipFile(jar)
        except zipfile.BadZipFile:
            continue
        with zf:
            for config in mixin_configs(zf):
                try:
                    data = json.loads(zf.read(config).decode('utf-8-sig'))
                except (ValueError, KeyError):
                    continue
                package = data.get('package', '').replace('.', '/')
                names = []
                for key in ('mixins', 'client', 'server'):
                    names += [(key, n) for n in data.get(key, [])]
                for key, name in names:
                    entry = f"{package}/{name.replace('.', '/')}.class"
                    try:
                        body = zf.read(entry)
                    except KeyError:
                        continue
                    if any(n in body for n in needles):
                        found.append((jar.name, config, key, name,
                                      bool(data.get('required', True))))
    for jar, config, key, name, required in found:
        print(f"{jar} | {config} | {key} | {name} | required={required}")
    print(f"{len(found)} mixin(s) citent {prefix}")


if __name__ == '__main__':
    main()
