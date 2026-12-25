#!/usr/bin/env python3
"""Aide locale, limitée à une seule page web ouverte dans Chrome visible.

Dépendances déjà présentes sur ce poste : requests et websocket-client.
Aucune donnée n'est envoyée ailleurs que vers l'URL explicitement demandée.
"""
import base64
import json
import sys
from pathlib import Path

import requests
import websocket

DEVTOOLS = "http://127.0.0.1:9222"


class Page:
    def __init__(self):
        tabs = requests.get(DEVTOOLS + "/json/list", timeout=5).json()
        matches = [tab for tab in tabs if tab.get("type") == "page"
                   and tab.get("url", "").startswith(("https://", "http://"))]
        if len(matches) != 1:
            raise RuntimeError("Une seule page web doit être ouverte ; trouvées : %d" % len(matches))
        self.tab = matches[0]
        self.ws = websocket.create_connection(self.tab["webSocketDebuggerUrl"],
                                              timeout=30, suppress_origin=True)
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


def main():
    if len(sys.argv) < 2:
        print("Usage : chrome_cdp.py resources | navigate URL | get URL | fetch URL SORTIE | move X Y | click X Y | screenshot SORTIE", file=sys.stderr)
        return 2
    page = Page()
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
            print("Usage : chrome_cdp.py resources | navigate URL | get URL | fetch URL SORTIE | move X Y | click X Y | screenshot SORTIE", file=sys.stderr)
            return 2
    finally:
        page.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
