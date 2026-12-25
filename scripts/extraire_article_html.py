"""Extrait le texte d'un <article data-testid=...> HTML local, sans réseau."""
import sys
from html.parser import HTMLParser
from pathlib import Path

BLOCKS = {'p', 'div', 'br', 'li', 'ul', 'ol', 'h1', 'h2', 'h3', 'h4',
          'blockquote', 'pre', 'tr', 'section', 'article'}
SKIPS = {'script', 'style', 'noscript', 'svg'}


class ArticleText(HTMLParser):
    def __init__(self, testid):
        super().__init__(convert_charrefs=True)
        self.testid = testid
        self.capturing = False
        self.found = False
        self.depth = 0
        self.skip = 0
        self.parts = []

    def handle_starttag(self, tag, attrs):
        attributes = dict(attrs)
        if not self.capturing:
            if tag == 'article' and attributes.get('data-testid') == self.testid:
                self.capturing = True
                self.found = True
                self.depth = 1
            return
        if tag == 'article':
            self.depth += 1
        if tag in SKIPS:
            self.skip += 1
        if not self.skip and tag in BLOCKS:
            self.parts.append('\n')

    def handle_startendtag(self, tag, attrs):
        if self.capturing and not self.skip and tag in BLOCKS:
            self.parts.append('\n')

    def handle_endtag(self, tag):
        if not self.capturing:
            return
        if tag in SKIPS and self.skip:
            self.skip -= 1
        if not self.skip and tag in BLOCKS:
            self.parts.append('\n')
        if tag == 'article':
            self.depth -= 1
            if self.depth == 0:
                self.capturing = False

    def handle_data(self, data):
        if self.capturing and not self.skip:
            self.parts.append(data + ' ')


def extract(html, testid='twitterArticleReadView'):
    parser = ArticleText(testid)
    parser.feed(html)
    parser.close()
    lines = [' '.join(line.split()) for line in ''.join(parser.parts).splitlines()]
    return parser.found, '\n'.join(line for line in lines if line) + '\n'


def main():
    if len(sys.argv) not in (3, 4):
        raise SystemExit('usage: extraire_article_html.py ENTREE.html SORTIE.txt [DATA_TESTID]')
    testid = sys.argv[3] if len(sys.argv) == 4 else 'twitterArticleReadView'
    html = Path(sys.argv[1]).read_text(encoding='utf-8')
    found, text = extract(html, testid)
    if not found:
        raise RuntimeError('article data-testid introuvable: ' + testid)
    Path(sys.argv[2]).write_text(text, encoding='utf-8')
    print({'testid': testid, 'characters': len(text), 'lines': len(text.splitlines())})


if __name__ == '__main__':
    main()
