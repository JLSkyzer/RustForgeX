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


def patcher(instance: Path, jar: str, config: str, retires: list) -> str:
    cible = instance / 'mods' / jar
    if not cible.exists():
        return f"absent : {cible}"
    journal = lire_journal(instance)
    deja = next((e for e in journal if e['jar'] == jar), None)
    original = dossier_essai(instance) / jar
    source = original if deja else cible
    with zipfile.ZipFile(source) as zf:
        if signe(zf):
            return f"refuse : {jar} est signe"
        brut = zf.read(config).decode('utf-8-sig')
        donnees = json.loads(brut)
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
        if not deja:
            dossier_essai(instance).mkdir(parents=True, exist_ok=True)
            shutil.copy2(cible, original)
        patche = cible.with_suffix('.rfx-patch.tmp')
        with zipfile.ZipFile(patche, 'w') as sortie:
            for info in zf.infolist():
                contenu = nouveau if info.filename == config else zf.read(info.filename)
                sortie.writestr(info, contenu, compress_type=info.compress_type)
    patche.replace(cible)
    entree = {'jar': jar, 'config': config, 'retires': retires}
    journal = [e for e in journal if e['jar'] != jar] + [entree]
    ecrire_journal(instance, journal)
    return f"patche : {jar} / {config} : {', '.join(n for _, n in enleves)}"


def restaurer(instance: Path) -> None:
    for entree in lire_journal(instance):
        original = dossier_essai(instance) / entree['jar']
        if original.exists():
            shutil.copy2(original, instance / 'mods' / entree['jar'])
            print(f"restaure : {entree['jar']}")
    chemin = dossier_essai(instance) / JOURNAL
    if chemin.exists():
        chemin.unlink()


def main() -> None:
    instance = Path(sys.argv[1])
    if len(sys.argv) >= 3 and sys.argv[2] == '--restaurer':
        restaurer(instance)
        return
    print(patcher(instance, sys.argv[2], sys.argv[3], sys.argv[4:]))


if __name__ == '__main__':
    main()
