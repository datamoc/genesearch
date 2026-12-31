#!/usr/bin/env python3
"""Aide locale, limitée à une page web ouverte dans Chrome visible.

Dépendances déjà présentes sur ce poste : requests et websocket-client.
Aucune donnée n'est envoyée ailleurs que vers l'URL explicitement demandée.

Avec plusieurs onglets web ouverts, définir la variable d'environnement CDP_TAB
pour choisir l'onglet cible. Trois formats acceptés :
    CDP_TAB=greg-wolf          # fragment d'URL
    CDP_TAB=0                  # numéro d'onglet (voir commande `tabs`)
    CDP_TAB=4DE9BF12...        # identifiant d'onglet (retourné par `open`)
Ex. :
    python scripts/chrome_cdp.py tabs
    CDP_TAB=0 python scripts/chrome_cdp.py resources
Sans CDP_TAB, le comportement d'origine est conservé (un seul onglet web requis).

Ouverture et fermeture d'onglets (commandes Target.* du websocket navigateur) :
    python scripts/chrome_cdp.py open URL [--background]
    python scripts/chrome_cdp.py close SELECTEUR   # id, index ou fragment d'URL
`open` affiche l'identifiant, l'index et l'URL du nouvel onglet ; `--background`
l'ouvre sans lui donner le focus. `close` exige un sélecteur explicite (argument
ou CDP_TAB) pour ne jamais fermer un onglet par ambiguïté.
"""
import base64
import json
import os
import sys
import time
from pathlib import Path

import requests
import websocket

DEVTOOLS = "http://127.0.0.1:9222"


def list_web_tabs():
    """Retourne la liste des onglets web (type=page, URL http/https)."""
    tabs = requests.get(DEVTOOLS + "/json/list", timeout=5).json()
    return [tab for tab in tabs if tab.get("type") == "page"
            and tab.get("url", "").startswith(("https://", "http://"))]


def select_tab(selector=None):
    """Retourne l'onglet web désigné : par identifiant, index ou fragment d'URL.

    Sans sélecteur, un seul onglet web doit exister. Lève RuntimeError sinon.
    """
    matches = list_web_tabs()
    if selector:
        # Sélection par identifiant d'onglet (retourné par `open`)
        by_id = [t for t in matches if t.get("id") == selector]
        if by_id:
            return by_id[0]
        # Sélection par numéro (index dans la liste des onglets web)
        if selector.isdigit():
            idx = int(selector)
            if idx >= len(matches):
                raise RuntimeError(
                    "Onglet #%d inexistant ; onglets web : %s"
                    % (idx, [(i, t.get("url", "")[:60]) for i, t in enumerate(matches)]))
            return matches[idx]
        # Sélection par fragment d'URL
        matches = [t for t in matches if selector in t.get("url", "")]
        if not matches:
            raise RuntimeError("Aucun onglet ne contient %r ; onglets : %s"
                               % (selector, [t.get("url", "") for t in list_web_tabs()]))
    if len(matches) != 1:
        raise RuntimeError("Une seule page web doit correspondre ; trouvées : %d" % len(matches))
    return matches[0]


def wait_for_tab(target_id, timeout=10.0):
    """Attend qu'un onglet créé par Target.createTarget apparaisse dans /json/list."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        tabs = requests.get(DEVTOOLS + "/json/list", timeout=5).json()
        for tab in tabs:
            if tab.get("type") == "page" and tab.get("id") == target_id:
                return tab
        time.sleep(0.2)
    raise RuntimeError("Onglet %s créé mais absent de /json/list après %.0f s"
                       % (target_id, timeout))


class Connection:
    """Websocket CDP minimal (pattern commun aux pages et au navigateur)."""

    def __init__(self, ws_url):
        self.ws = websocket.create_connection(ws_url, timeout=30, suppress_origin=True)
        self.next_id = 0

    def close(self):
        self.ws.close()

    def call(self, method, params=None):
        self.next_id += 1
        identifier = self.next_id
        self.ws.send(json.dumps({"id": identifier, "method": method,
                                 "params": params or {}}))
        while True:
            message = json.loads(self.ws.recv())
            if message.get("id") != identifier:
                continue
            if "error" in message:
                raise RuntimeError(message["error"])
            return message.get("result", {})


class Browser(Connection):
    """Commandes Target.* : elles se parlent au websocket du navigateur."""

    def __init__(self):
        version = requests.get(DEVTOOLS + "/json/version", timeout=5).json()
        super().__init__(version["webSocketDebuggerUrl"])

    def open_tab(self, url, background=False):
        """Ouvre un nouvel onglet ; retourne son identifiant (targetId)."""
        result = self.call("Target.createTarget",
                           {"url": url, "background": bool(background)})
        return result["targetId"]

    def close_tab(self, target_id):
        """Ferme l'onglet désigné par son identifiant."""
        return self.call("Target.closeTarget", {"targetId": target_id})


class Page(Connection):
    def __init__(self, tab_selector=None):
        self.tab = select_tab(tab_selector)
        super().__init__(self.tab["webSocketDebuggerUrl"])

    def evaluate(self, expression):
        result = self.call("Runtime.evaluate", {
            "expression": expression, "returnByValue": True, "awaitPromise": True,
        })
        if "exceptionDetails" in result:
            raise RuntimeError(result["exceptionDetails"])
        return result.get("result", {}).get("value")


def resources(page):
    return page.evaluate("""(() => ({
      title: document.title,
      url: location.href,
      text: document.body ? document.body.innerText.slice(0, 10000) : '',
      links: Array.from(document.querySelectorAll('a[href]')).slice(0, 200).map(a => ({
        text: (a.innerText || '').trim().slice(0, 300), href: a.href
      })),
      images: Array.from(document.images).map(img => ({
        src: img.currentSrc || img.src, alt: img.alt,
        width: img.naturalWidth, height: img.naturalHeight
      })),
      resources: performance.getEntriesByType('resource').map(entry => entry.name)
        .filter(url => /image|iiif|canvas|ark:/i.test(url))
    }))()""")


def fetch_image(page, url, output):
    expression = """(async () => {
      const response = await fetch(%s, {credentials: 'include'});
      const buffer = await response.arrayBuffer();
      const bytes = new Uint8Array(buffer);
      let binary = '';
      for (let i = 0; i < bytes.length; i += 32768) {
        binary += String.fromCharCode.apply(null, bytes.subarray(i, i + 32768));
      }
      return {status: response.status, type: response.headers.get('content-type'),
              url: response.url, data: btoa(binary)};
    })()""" % json.dumps(url)
    result = page.evaluate(expression)
    if not result or result.get("status") != 200:
        raise RuntimeError("Téléchargement refusé : %r" % result)
    if not (result.get("type") or "").startswith("image/"):
        raise RuntimeError("Ce n'est pas une image : %r" % result.get("type"))
    data = base64.b64decode(result["data"])
    path = Path(output)
    path.write_bytes(data)
    print(json.dumps({"path": str(path), "bytes": len(data), "type": result["type"],
                      "url": result["url"]}, ensure_ascii=False))


def fetch_text(page, url):
    expression = """(async () => {
      const response = await fetch(%s, {credentials: 'include'});
      return {status: response.status, type: response.headers.get('content-type'),
              url: response.url, text: await response.text()};
    })()""" % json.dumps(url)
    print(json.dumps(page.evaluate(expression), ensure_ascii=False, indent=2))


def move_mouse(page, x, y):
    page.call("Input.dispatchMouseEvent", {
        "type": "mouseMoved", "x": float(x), "y": float(y),
    })
    return resources(page)


def click_mouse(page, x, y):
    page.call("Input.dispatchMouseEvent", {
        "type": "mouseMoved", "x": float(x), "y": float(y),
    })
    for event_type in ("mousePressed", "mouseReleased"):
        page.call("Input.dispatchMouseEvent", {
            "type": event_type, "x": float(x), "y": float(y),
            "button": "left", "clickCount": 1,
        })
    return resources(page)


def screenshot(page, output):
    result = page.call("Page.captureScreenshot", {
        "format": "png", "captureBeyondViewport": False,
    })
    data = base64.b64decode(result["data"])
    path = Path(output)
    path.write_bytes(data)
    print(json.dumps({"path": str(path), "bytes": len(data),
                      "url": page.evaluate("location.href")}, ensure_ascii=False))


USAGE = ("Usage : chrome_cdp.py tabs | open URL [--background] | close SELECTEUR"
         " | resources | navigate URL | get URL | fetch URL SORTIE"
         " | move X Y | click X Y | screenshot SORTIE")


def main():
    if len(sys.argv) < 2:
        print(USAGE, file=sys.stderr)
        return 2
    if sys.argv[1] == "tabs" and len(sys.argv) == 2:
        tabs = list_web_tabs()
        result = [{"index": i, "id": t.get("id", ""), "title": t.get("title", ""),
                   "url": t.get("url", "")}
                  for i, t in enumerate(tabs)]
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0
    if sys.argv[1] == "open" and len(sys.argv) in (3, 4):
        background = "--background" in sys.argv[3:] or "-b" in sys.argv[3:]
        browser = Browser()
        try:
            target_id = browser.open_tab(sys.argv[2], background=background)
        finally:
            browser.close()
        tab = wait_for_tab(target_id)
        tabs = list_web_tabs()
        index = next((i for i, t in enumerate(tabs) if t.get("id") == target_id), None)
        print(json.dumps({"id": target_id, "index": index,
                          "title": tab.get("title", ""), "url": tab.get("url", ""),
                          "background": background}, ensure_ascii=False, indent=2))
        return 0
    if sys.argv[1] == "close" and len(sys.argv) in (2, 3):
        selector = sys.argv[2] if len(sys.argv) == 3 else os.environ.get("CDP_TAB")
        if not selector:
            print("close exige un sélecteur (id, index ou fragment d'URL), "
                  "en argument ou via CDP_TAB, pour ne fermer aucun onglet par ambiguïté.",
                  file=sys.stderr)
            return 2
        tab = select_tab(selector)
        browser = Browser()
        try:
            browser.close_tab(tab["id"])
        finally:
            browser.close()
        print(json.dumps({"closed": tab.get("id", ""), "url": tab.get("url", "")},
                         ensure_ascii=False, indent=2))
        return 0
    page = Page(os.environ.get("CDP_TAB"))
    try:
        if sys.argv[1] == "resources" and len(sys.argv) == 2:
            print(json.dumps(resources(page), ensure_ascii=False, indent=2))
        elif sys.argv[1] == "navigate" and len(sys.argv) == 3:
            print(json.dumps(page.call("Page.navigate", {"url": sys.argv[2]}), ensure_ascii=False))
        elif sys.argv[1] == "get" and len(sys.argv) == 3:
            fetch_text(page, sys.argv[2])
        elif sys.argv[1] == "fetch" and len(sys.argv) == 4:
            fetch_image(page, sys.argv[2], sys.argv[3])
        elif sys.argv[1] == "move" and len(sys.argv) == 4:
            print(json.dumps(move_mouse(page, sys.argv[2], sys.argv[3]), ensure_ascii=False, indent=2))
        elif sys.argv[1] == "click" and len(sys.argv) == 4:
            print(json.dumps(click_mouse(page, sys.argv[2], sys.argv[3]), ensure_ascii=False, indent=2))
        elif sys.argv[1] == "screenshot" and len(sys.argv) == 3:
            screenshot(page, sys.argv[2])
        else:
            print(USAGE, file=sys.stderr)
            return 2
    finally:
        page.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
