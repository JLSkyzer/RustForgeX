"""Resume les resultats d'un essai : ce que RUSTFORGE-X a dit, ce que le pilote a fait.

Usage : python analyser_essai.py <dossier de resultats> [--chat] [--metriques]

Ne produit aucun chiffre qui ne vienne pas d'un fichier du dossier.
"""
import json
import re
import sys
from pathlib import Path

MOTIFS_JOURNAL = re.compile(
    r"RUSTFORGE-X|rustforgex|Graphe d'appel|talonnage A/A|Base des unit|rfx\.|"
    r"MixinApplyError|InvalidInjection|Caused by: org.spongepowered|\[rfxessai\]")

FAMILLES = ('rfx.tick', 'rfx.profiler', 'rfx.probes', 'rfx.callgraph', 'rfx.dataflow',
            'rfx.dep', 'rfx.decision', 'rfx.risk', 'rfx.compat', 'rfx.experiment',
            'rfx.db', 'rfx.hook', 'rfx.scheduler', 'rfx.analysis')


def lignes(chemin: Path):
    if chemin.exists():
        yield from chemin.read_text(encoding='utf-8', errors='replace').splitlines()


def resume_json(dossier: Path) -> None:
    for nom in ('resume.json', 'termine.json'):
        chemin = dossier / nom
        if chemin.exists():
            print(f"== {nom}")
            print(chemin.read_text(encoding='utf-8'))


def journal_pilote(dossier: Path) -> None:
    print('== journal du pilote')
    for ligne in lignes(dossier / 'journal.log'):
        print(ligne)


def lignes_rfx(dossier: Path) -> None:
    for nom in ('latest.log', 'debug.log'):
        trouvees = [l for l in lignes(dossier / nom) if MOTIFS_JOURNAL.search(l)]
        # debug.log contient des milliers de lignes de transformateurs : on les ecarte.
        trouvees = [l for l in trouvees if 'Adding transformer' not in l]
        print(f"== {nom} : {len(trouvees)} ligne(s) utiles (les 80 dernieres)")
        for ligne in trouvees[-80:]:
            print(ligne[:300])


def crashs(dossier: Path) -> None:
    for crash in sorted(dossier.glob('crash-*.txt')):
        print(f"== {crash.name}")
        texte = crash.read_text(encoding='utf-8', errors='replace').splitlines()
        for i, ligne in enumerate(texte):
            if ligne.startswith('Description:') or ligne.startswith('Caused by'):
                print(ligne[:400])
            if i > 400:
                break


def metriques(dossier: Path) -> None:
    rapports = sorted(dossier.glob('rfx-report-*.json'))
    if not rapports:
        print('== aucun rapport')
        return
    dernier = rapports[-1]
    donnees = json.loads(dernier.read_text(encoding='utf-8'))
    print(f"== metriques de {dernier.name} ({len(donnees.get('metrics', []))} au total)")
    for m in donnees.get('metrics', []):
        nom = m.get('name', '')
        if nom.startswith(FAMILLES):
            print(f"{nom} = {m.get('value')} {m.get('unit', '')}")


def gestionnaires(dossier: Path) -> None:
    """Le releve de C-06 (ADR-098) : ce qui a ete lu, et ce qui reste inconnu."""
    releves = sorted(dossier.glob('rfx-events-*.json'))
    if not releves:
        print("== aucun releve des gestionnaires d'evenements")
        return
    for releve in releves:
        donnees = json.loads(releve.read_text(encoding='utf-8'))
        chaines = donnees.get('events', [])
        tous = [g for chaine in chaines for g in chaine['handlers']]
        print(f"== {releve.name} : echec = {donnees.get('failure')}")
        print(f"{len(chaines)} type(s), {len(tous)} gestionnaire(s), "
              f"{sum(g['owner'] == 'unknown' for g in tous)} sans mod, "
              f"{sum(g['target'] == 'unknown' for g in tous)} sans cible, "
              f"{sum(g['priority'] is None for g in tous)} sans priorite, "
              f"{sum(not c['handlers'] for c in chaines)} type(s) sans gestionnaire")
        for chaine in sorted(chaines, key=lambda c: -len(c['handlers']))[:10]:
            mods = {g['owner'] for g in chaine['handlers']}
            print(f"  {chaine['type']} : {len(chaine['handlers'])} gestionnaire(s), "
                  f"{len(mods)} proprietaire(s)")


def main() -> None:
    dossier = Path(sys.argv[1])
    resume_json(dossier)
    journal_pilote(dossier)
    lignes_rfx(dossier)
    crashs(dossier)
    gestionnaires(dossier)
    if '--metriques' in sys.argv:
        metriques(dossier)
    if '--chat' in sys.argv:
        print('== chat')
        for ligne in lignes(dossier / 'chat.log'):
            print(ligne[:300])


if __name__ == '__main__':
    main()
