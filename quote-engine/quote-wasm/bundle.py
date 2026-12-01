"""Splices the page into one HTML file: `page/index.html` with the wasm-bindgen glue, the wasm (base64) and `page/main.js` inlined. Usage: bundle.py <wasm-bindgen out dir> <output html>."""

import base64
import sys
from pathlib import Path

HERE = Path(__file__).parent


def main(pkg: Path, out: Path) -> None:
    page = (HERE / "page/index.html").read_text()
    main_js = (HERE / "page/main.js").read_text()
    if "</script" in main_js.lower():
        sys.exit("page/main.js contains </script: it would end the inline script early")
    parts = {
        "{{GLUE}}": base64.b64encode((pkg / "quote_wasm.js").read_bytes()).decode(),
        "{{WASM}}": base64.b64encode((pkg / "quote_wasm_bg.wasm").read_bytes()).decode(),
        "{{MAIN}}": main_js,
    }
    for mark, text in parts.items():
        if page.count(mark) != 1:
            sys.exit(f"page/index.html: {mark} must appear once")
        page = page.replace(mark, text)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(page)


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
