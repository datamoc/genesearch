"""python -m unittest outils/test_comparer_svg.py"""
import os, sys, tempfile, unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from comparer_svg import compare, points_du_chemin

DEBUT = "<svg xmlns='http://www.w3.org/2000/svg'>"
CARRE = "<path id='{0}' d='M0,0 L10,0 L10,20 L0,20 Z' fill='#112233'{1}/>"
TEXTE = "<text id='t' x='5' y='5'>{}</text>"


class Comparer(unittest.TestCase):
    def compare(self, avant, apres):
        with tempfile.TemporaryDirectory() as dossier:
            chemins = [os.path.join(dossier, nom) for nom in ('avant.svg', 'apres.svg')]
            for chemin, contenu in zip(chemins, (avant, apres)):
                with open(chemin, 'w', encoding='utf-8') as fichier:
                    fichier.write(DEBUT + contenu + '</svg>')
            return compare(*chemins)

    def test_sans_changement(self):
        self.assertEqual(self.compare(CARRE.format('a', ''), CARRE.format('a', '')), [])

    def test_chemin_relatif_equivalent(self):
        self.assertEqual(points_du_chemin('m0,0 h10 v20 h-10 z'), points_du_chemin('M0,0 L10,0 L10,20 L0,20 Z'))

    def test_deplacement_et_rotation(self):
        avant = CARRE.format('a', '')
        self.assertEqual(self.compare(avant, CARRE.format('a', " transform='translate(7,-3)'")), ['a : déplacée de (+7, -3)'])
        self.assertEqual(self.compare(avant, CARRE.format('a', " transform='rotate(30,40,50)'")),
                         ['a : tournée de +30.0° autour de (40, 50)'])

    def test_groupe_deplace_en_une_phrase(self):
        pieces = CARRE.format('a', '') + CARRE.format('b', '')
        avant = f"<g data-groupe='Marié'>{pieces}</g>"
        apres = f"<g data-groupe='Marié' transform='translate(50)'>{pieces}</g>"
        self.assertEqual(self.compare(avant, apres), ['Marié (tout le groupe) : déplacée de (+50, +0)'])

    def test_ecarts_infimes_de_signe_oppose(self):
        haut, bas = CARRE.format('a', " transform='translate(50,-.01)'"), CARRE.format('b', " transform='translate(50,.01)'")
        avant = "<g data-groupe='Marié'>" + CARRE.format('a', '') + CARRE.format('b', '') + '</g>'
        self.assertEqual(self.compare(avant, f"<g data-groupe='Marié'>{haut}{bas}</g>"),
                         ['Marié (tout le groupe) : déplacée de (+50, +0)'])

    def test_couleur_dans_le_style_et_texte(self):
        avant = CARRE.format('a', '') + TEXTE.format('1843')
        apres = CARRE.format('a', " style='fill:#ff0000'") + TEXTE.format('1844')
        self.assertEqual(self.compare(avant, apres),
                         ['a : couleur « #112233 » -> « #ff0000 »', 't : texte « 1843 » -> « 1844 »'])

    def test_ajout_suppression_et_ordre(self):
        a, b, c, d = (CARRE.format(nom, '') for nom in 'abcd')
        self.assertEqual(self.compare(a + b, a + c), ['b : supprimée', 'c : ajoutée'])
        self.assertEqual(self.compare(a + b + c + d, b + c + d + a), ["a : passe devant ou derrière d'autres pièces"])


if __name__ == '__main__':
    unittest.main()
