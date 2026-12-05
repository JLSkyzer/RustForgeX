"""Retire un mixin de la configuration d'un JAR, en gardant l'original.

Usage :
    python patch_mixin.py <instance> <jar dans mods/> <configuration> <mixin> [<mixin> ...]
    python patch_mixin.py <instance> --restaurer

Quand un mod met a jour une bibliotheque (ici JEI), les mixins d'un autre mod qui visent
cette bibliotheque peuvent ne plus correspondre : le chargement echoue. Retirer ce seul
mixin de la liste de la configuration laisse le reste du mod intact ; la fonction qu'il
assurait est perdue (a decrire a l'utilisateur), rien d'autre.

Aucune classe n'est modifiee : seul le fichier JSON de configuration change. L'original est
copie dans `<instance>/rfx-essai/originaux/` avec la liste des changements
(`patches.json`), ce qui permet `--restaurer`. Un JAR signe est refuse : le modifier
casserait sa signature.
"""
import json
import shutil
import sys
import zipfile
from pathlib import Path

JOURNAL = 'patches.json'


def dossier_essai(instance: Path) -> Path:
    return instance / 'rfx-essai' / 'originaux'


def lire_journal(instance: Path) -> list:
    chemin = dossier_essai(instance) / JOURNAL
    return json.loads(chemin.read_text(encoding='utf-8')) if chemin.exists() else []


def ecrire_journal(instance: Path, journal: list) -> None:
    dossier = dossier_essai(instance)
    dossier.mkdir(parents=True, exist_ok=True)
    (dossier / JOURNAL).write_text(json.dumps(journal, indent=2, ensure_ascii=False),
                                   encoding='utf-8')


def signe(zf: zipfile.ZipFile) -> bool:
    return any(n.startswith('META-INF/') and n.upper().endswith(('.SF', '.RSA', '.DSA'))
               for n in zf.namelist())


def meme_version(original: Path, courant: Path, configs: set) -> bool:
    """`courant` est `original`, aux configurations retouchees pres : memes entrees, et memes
    contenus partout ailleurs. Sinon le mod a ete mis a jour sous le meme nom."""
    try:
        with zipfile.ZipFile(original) as a, zipfile.ZipFile(courant) as b:
            def table(zf):
                return {i.filename: None if i.filename in configs else (i.CRC, i.file_size)
                        for i in zf.infolist()}
            return table(a) == table(b)
    except (OSError, zipfile.BadZipFile):
        return False


def ecarter(original: Path) -> Path:
    """Garde un original perime sous un nom libre, sans rien ecraser."""
    rang = 1
    while True:
        cible = original.with_name(f'{original.name}.ancien-{rang}')
        if not cible.exists():
            original.rename(cible)
            return cible
        rang += 1


def patcher(instance: Path, jar: str, config: str, retires: list) -> str:
    cible = instance / 'mods' / jar
    if not cible.exists():
        return f"absent : {cible}"
    journal = lire_journal(instance)
    entrees = [e for e in journal if e['jar'] == jar]
    original = dossier_essai(instance) / jar
    configs = {e['config'] for e in entrees}
    a_jour = bool(entrees) and original.exists() and meme_version(original, cible, configs)
    # Toujours partir du JAR en place : il porte deja les retraits precedents, et c'est la
    # version que le joueur a.
    with zipfile.ZipFile(cible) as zf:
        if signe(zf):
            return f"refuse : {jar} est signe"
        donnees = json.loads(zf.read(config).decode('utf-8-sig'))
        enleves = []
        for cle in ('mixins', 'client', 'server'):
            liste = donnees.get(cle)
            if not liste:
                continue
            for nom in retires:
                if nom in liste:
                    liste.remove(nom)
                    enleves.append((cle, nom))
        if not enleves:
            return f"rien a retirer dans {config} de {jar}"
        nouveau = json.dumps(donnees, indent=2, ensure_ascii=False).encode('utf-8')
        if not a_jour:
            dossier_essai(instance).mkdir(parents=True, exist_ok=True)
            if original.exists():
                print(f"original d'une autre version garde : {ecarter(original)}")
            shutil.copy2(cible, original)
            journal = [e for e in journal if e['jar'] != jar]
        patche = cible.with_suffix('.rfx-patch.tmp')
        with zipfile.ZipFile(patche, 'w') as sortie:
            for info in zf.infolist():
                contenu = nouveau if info.filename == config else zf.read(info.filename)
                sortie.writestr(info, contenu, compress_type=info.compress_type)
    # Le journal d'abord : un arret avant le remplacement laisse un JAR intact et restaurable.
    ancienne = next((e for e in journal if e['jar'] == jar and e['config'] == config), None)
    cumul = list(ancienne['retires']) if ancienne else []
    cumul += [n for _, n in enleves if n not in cumul]
    journal = [e for e in journal if e is not ancienne]
    ecrire_journal(instance, journal + [{'jar': jar, 'config': config, 'retires': cumul}])
    patche.replace(cible)
    return f"patche : {jar} / {config} : {', '.join(n for _, n in enleves)}"


def restaurer(instance: Path) -> bool:
    """Remet les originaux. Rend `False` s'il reste un patch qui n'a pas pu etre defait."""
    journal = lire_journal(instance)
    restantes = []
    for jar in dict.fromkeys(e['jar'] for e in journal):
        entrees = [e for e in journal if e['jar'] == jar]
        original = dossier_essai(instance) / jar
        cible = instance / 'mods' / jar
        if not original.exists():
            print(f"original absent, rien n'est remis : {original}")
        elif not cible.exists():
            # Le recopier creerait un doublon avec la version qui l'a remplace.
            print(f"{jar} n'est plus dans mods/ : original garde dans {original}")
        elif not meme_version(original, cible, {e['config'] for e in entrees}):
            print(f"{jar} a change depuis le patch : laisse tel quel, ancien original {original}")
            continue
        else:
            try:
                shutil.copy2(original, cible)
                print(f"restaure : {jar}")
                continue
            except OSError as e:
                print(f"restauration impossible de {jar} : {e}")
        restantes.extend(entrees)
    if restantes:
        ecrire_journal(instance, restantes)
        return False
    (dossier_essai(instance) / JOURNAL).unlink(missing_ok=True)
    return True


def main() -> int:
    instance = Path(sys.argv[1])
    if len(sys.argv) >= 3 and sys.argv[2] == '--restaurer':
        return 0 if restaurer(instance) else 1
    print(patcher(instance, sys.argv[2], sys.argv[3], sys.argv[4:]))
    return 0


if __name__ == '__main__':
    sys.exit(main())
