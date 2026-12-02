"""Genere `chantier.txt` : les commandes qui batissent le banc d'essai en altitude.

Usage : python generer_chantier.py [sortie]   (defaut : chantier.txt a cote du script)

Le banc est une grande plateforme en altitude, loin de toute grotte, avec de quoi occuper un
serveur : des reseaux Create qui tournent, des anneaux de tremies qui font circuler des
objets, des fours qui cuisent, des horloges a observateurs, et un enclos pour les mobs.
Tout est place relativement au joueur (`~`), que le pilote met d'abord a 200 de hauteur.

Chaque ligne est une commande sans barre oblique. Les etats de blocs de Create viennent des
fichiers `blockstates` du JAR create-1.20.1-6.0.8 du modpack, pas de la memoire.

Plan (x vers l'est, z vers le sud ; la plateforme couvre x -40..80, z -40..40) :
  z -36..-9   10 rangees Create : un moteur creatif et 75 arbres
  z  -4..14   10 anneaux de tremies, 42 tremies chacun, des objets qui tournent sans fin
  z  20       74 fours (37 simples, 37 hauts fourneaux), minerai et charbon
  z  28       26 paires d'observateurs qui s'appellent l'un l'autre
  x  40..79   l'enclos des mobs, enveloppe de barrieres
"""
import sys
from pathlib import Path


def commandes() -> list:
    c = []
    ajouter = c.append

    # Le decor : jour, ni meteo ni apparition de mobs hostiles, qui fausseraient l'essai.
    for ligne in ("gamemode spectator",
                  "tp @s ~ 200 ~",
                  "gamerule sendCommandFeedback false",
                  "gamerule doDaylightCycle false",
                  "gamerule doWeatherCycle false",
                  "gamerule doMobSpawning false",
                  "time set day",
                  "weather clear"):
        ajouter(ligne)

    # La plateforme, un bloc sous les pieds du joueur.
    ajouter("fill ~-40 ~-1 ~-40 ~80 ~-1 ~40 minecraft:stone")

    # Reseaux Create : un moteur creatif au bout de chaque rangee d'arbres.
    for i in range(10):
        z = -36 + 3 * i
        ajouter(f"fill ~-37 ~ ~{z} ~37 ~ ~{z} create:shaft[axis=x]")
        ajouter(f"setblock ~-38 ~ ~{z} create:creative_motor[facing=east]")

    # Anneaux de tremies : chaque tremie vide dans la suivante, la derniere dans la premiere.
    largeur, profondeur = 13, 8   # le dernier anneau finit en x = 39, la cloture est en x = 40
    for rangee, z0 in enumerate((-4, 6)):
        for k in range(5):
            x0 = -38 + 16 * k
            ajouter(f"fill ~{x0} ~ ~{z0} ~{x0 + largeur - 1} ~ ~{z0} minecraft:hopper[facing=east]")
            ajouter(f"fill ~{x0 + largeur} ~ ~{z0} ~{x0 + largeur} ~ ~{z0 + profondeur - 1} "
                    f"minecraft:hopper[facing=south]")
            ajouter(f"fill ~{x0 + largeur} ~ ~{z0 + profondeur} ~{x0 + 1} ~ ~{z0 + profondeur} "
                    f"minecraft:hopper[facing=west]")
            ajouter(f"fill ~{x0} ~ ~{z0 + profondeur} ~{x0} ~ ~{z0 + 1} minecraft:hopper[facing=north]")
            # Un objet sur quatre : de quoi circuler sans jamais remplir l'anneau.
            for dx in range(0, largeur, 4):
                ajouter(f"item replace block ~{x0 + dx} ~ ~{z0} container.0 with minecraft:cobblestone 1")
            for dx in range(2, largeur, 4):
                ajouter(f"item replace block ~{x0 + largeur - dx} ~ ~{z0 + profondeur} "
                        f"container.0 with minecraft:cobblestone 1")

    # Fours : du minerai a cuire et du charbon pour des heures.
    ajouter("fill ~-38 ~ ~20 ~-2 ~ ~20 minecraft:furnace[facing=south]")
    ajouter("fill ~2 ~ ~20 ~38 ~ ~20 minecraft:blast_furnace[facing=south]")
    for x in list(range(-38, -1)) + list(range(2, 39)):
        ajouter(f"item replace block ~{x} ~ ~20 container.0 with minecraft:raw_iron 64")
        ajouter(f"item replace block ~{x} ~ ~20 container.1 with minecraft:coal 64")

    # Horloges a observateurs : deux observateurs face a face se declenchent sans fin.
    for i in range(26):
        x = -38 + 3 * i
        ajouter(f"setblock ~{x} ~ ~28 minecraft:observer[facing=east]")
        ajouter(f"setblock ~{x + 1} ~ ~28 minecraft:observer[facing=west]")

    # L'enclos : deux barrieres de haut, pour que ni villageois ni vaches n'en sortent.
    ajouter("fill ~40 ~ ~-39 ~79 ~1 ~39 minecraft:oak_fence hollow")

    # Les reponses de commandes doivent revenir : `/rfx` repond par ce canal.
    ajouter("gamerule sendCommandFeedback true")
    return c


def main() -> None:
    sortie = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).with_name('chantier.txt')
    lignes = commandes()
    sortie.write_text('\n'.join(lignes) + '\n', encoding='utf-8')
    print(f"{len(lignes)} commandes ecrites dans {sortie}")


if __name__ == '__main__':
    main()
