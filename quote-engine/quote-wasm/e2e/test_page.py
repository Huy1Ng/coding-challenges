"""The wasm page in real browsers: the worked examples through the JSON box, one order through the form fields, a broken line and a fatal error each refused while the page goes on.

The page is one file opened from disk, as a user would: run `../build.sh` first. The worked examples are the challenge's (`coding-challenge-4/examples`), worked against its data folder, which the page bakes in.
"""

import json
from pathlib import Path

import pytest
from playwright.sync_api import Page, expect

HERE = Path(__file__).parent
PAGE = HERE.parent / "dist/quote-engine.html"
EXAMPLES = HERE.parent.parent.parent / "coding-challenge-4/examples/worked-examples.json"


@pytest.fixture
def ready(page: Page) -> Page:
    if not PAGE.exists():
        pytest.fail(f"{PAGE} is missing: run ../build.sh first")
    page.goto(PAGE.resolve().as_uri())
    expect(page.locator("#send")).to_be_enabled()
    return page


def send_line(page: Page, line: str, sent_before: int) -> dict:
    page.fill("#line", line)
    page.click("#send")
    expect(page.locator("#history li")).to_have_count(sent_before + 1)
    return json.loads(page.text_content("#result"))


def test_worked_examples(ready: Page):
    blocks = json.loads(EXAMPLES.read_text())
    wrong = []
    for block in blocks:
        ready.click("#reset")  # each block from capacity with nothing used, as the native test does
        for i, (order, expected) in enumerate(zip(block["orders"], block["expected"], strict=True)):
            got = send_line(ready, json.dumps(order, ensure_ascii=False), i)
            if got != expected:
                wrong.append(f"{block['name']}\n  expected {expected}\n  got      {got}")
    assert not wrong, "wrong blocks:\n" + "\n".join(wrong)


def test_form_builds_the_line(ready: Page):
    fields = {
        "order_id": "order-0001",
        "created_at": "2025-06-30",
        "from.province": "Bình Dương",
        "from.district": "Thủ Dầu Một",
        "from.ward": "Phú Cường",
        "to.province": "Hồ Chí Minh",
        "to.district": "Quận 1",
        "to.ward": "Bến Nghé",
        "weight_g": "1500",
        "length_cm": "",
        "width_cm": "",
        "height_cm": "",
    }
    for name, value in fields.items():
        ready.fill(f'[name="{name}"]', value)
    block = next(b for b in json.loads(EXAMPLES.read_text()) if b["name"] == "order-0001")
    assert json.loads(ready.input_value("#line")) == block["orders"][0]

    ready.click("#send")
    expect(ready.locator("#history li")).to_have_count(1)
    assert json.loads(ready.text_content("#result")) == block["expected"][0]
    assert ready.input_value('[name="order_id"]') == "order-0002"


def test_a_broken_line_is_refused_and_the_page_goes_on(ready: Page):
    ready.fill("#line", '{"order_id": "no-date"}')  # created_at missing: the CLI stops here, the page shows it
    ready.click("#send")
    expect(ready.locator("#history li")).to_have_count(1)
    assert ready.text_content("#result").startswith("error: ")
    expect(ready.locator("#send")).to_be_enabled()

    ready.click('[name="weight_g"]')
    ready.keyboard.type("0")  # a form change rewrites the line from the fields: 15000 g
    got = send_line(ready, ready.input_value("#line"), 1)
    assert got["status"] == "quoted"


def test_a_fatal_error_takes_nothing_and_the_page_goes_on(ready: Page):
    ready.fill('[name="created_at"]', "9999-12-31")  # room found on the last day, then the promise falls past the calendar
    ready.click("#send")
    expect(ready.locator("#history li")).to_have_count(1)
    assert "past the end of the calendar" in ready.text_content("#result")
    expect(ready.locator("#send")).to_be_enabled()

    ready.fill('[name="created_at"]', "2025-06-30")
    got = send_line(ready, ready.input_value("#line"), 1)
    assert got["status"] == "quoted"
    assert got["pickup_date"] == "2025-06-30"
