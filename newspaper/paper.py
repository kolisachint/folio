# /// script
# requires-python = ">=3.11"
# dependencies = [
#   "certifi",
#   "feedparser>=6,<7",
#   "pillow>=11",
#   "trafilatura>=2,<3",
#   "typst==0.15.2",
# ]
# ///
"""Print the week's news as one newspaper, the size of the reMarkable 2 screen.

Run it with ./newspaper/refresh. What it prints is chosen in paper.toml, how it
looks is in paper.typ. It gathers, picks, reads and sets, in that order; the
finished PDF replaces the old one only when all of that has worked.
"""

import argparse
import concurrent.futures as cf
import datetime as dt
import hashlib
import html
import io
import json
import os
import random
import secrets
import socket
import re
import ssl
import subprocess
import sys
import time
import tomllib
import urllib.parse
import urllib.request
import zoneinfo
from pathlib import Path

import certifi
import feedparser
import trafilatura
import typst
from PIL import Image, ImageEnhance, ImageOps

HERE = Path(__file__).resolve().parent
OUT = HERE / "out"  # git-ignored: the paper is for its reader only
CACHE = OUT / "cache"
SEEN = OUT / "seen.json"  # headlines of the week, so each refresh adds to it
TLS = ssl.create_default_context(cafile=certifi.where())
DEVANAGARI = re.compile(r"[\u0900-\u097f]")
AGENT = "Mozilla/5.0 (Macintosh; personal weekly newspaper)"
STOP = set(
    "the a an and or of to in on for at by with from as is are was were be been has have had it its his her "
    "their this that after before over under into out up down not no new says said say will would can could "
    "who what why how when where more most than first last year years day days amid against about "
    "और लिए नहीं कहा बाद एक साथ किया गया गई रहा रही हुआ हुई पर को का की के में से है हैं आणि आहे आहेत नाही झाला झाली केली केला यांनी यांच्या मध्ये साठी मोठी मोठा".split()
)


def log(*words):
    print(*words, file=sys.stderr, flush=True)


# ---- gathering ----------------------------------------------------------------


def get(url, keep_hours=0.0):
    """The bytes at url, from the cache if it is younger than keep_hours."""
    file = CACHE / hashlib.sha1(url.encode()).hexdigest()
    if keep_hours and file.exists() and time.time() - file.stat().st_mtime < keep_hours * 3600:
        return file.read_bytes()
    ask = urllib.request.Request(url, headers={"User-Agent": AGENT})
    with urllib.request.urlopen(ask, timeout=15, context=TLS) as answer:
        data = answer.read(20_000_000)
    if keep_hours:
        file.write_bytes(data)
    return data


def plain(text):
    for _ in range(2):  # some feeds escape their HTML twice
        text = html.unescape(re.sub(r"<[^>]+>", " ", text or ""))
    text = re.sub(r"\s+", " ", text).strip()
    text = re.sub(r"(\w) (['’]s\b)", r"\1\2", text)
    text = re.sub(r"\s+ः", ":", text)  # a visarga typed for a colon
    text = re.sub(r"(?<=[\u0900-\u097f]):(?=[\u0900-\u097f])", ": ", text)
    # Printer's quotes and dashes.
    text = re.sub(r"(^|[\s(\[—–\"'])\"(?=\S)", r"\1“", text).replace('"', "”")
    text = re.sub(r"(^|[\s(\[—–“])'(?=\S)", r"\1‘", text).replace("'", "’")
    return re.sub(r" -{1,2} ", " – ", text)


def untag(text):
    """"Pune Fire : पुण्यात आग" without the English tag, which is for search engines."""
    return re.sub(r"^[A-Za-z0-9 ,.'’‘“”!?&|/()-]+\s*[:|]\s*(?=[^A-Za-z]*[\u0900-\u097f])", "", text)


def repeats(text, title):
    a, b = words_of(text), words_of(title)
    return bool(a) and len(a & b) >= 0.75 * len(a)


def words_of(text):
    return {w for w in re.findall(r"[a-z0-9\u0900-\u0963]{3,}", text.lower()) if w not in STOP}


def picture_of(entry):
    found = [(int(m.get("width") or 0), m["url"]) for m in entry.get("media_content", []) if m.get("url")
             and m.get("medium", "image") == "image" and "video" not in m.get("type", "")]
    found += [(int(m.get("width") or 0), m["url"]) for m in entry.get("media_thumbnail", []) if m.get("url")]
    found += [(0, e["href"]) for e in entry.get("enclosures", []) if e.get("type", "").startswith("image") and e.get("href")]
    if not found:
        return ""
    return re.sub(r"(ichef\.bbci\.co\.uk/\w+/\w+)/\d+/", r"\1/1024/", max(found)[1])


def paper_name(link):
    host = urllib.parse.urlparse(link).netloc.lower().removeprefix("www.")
    known = {"bbc.co.uk": "BBC", "bbc.com": "BBC", "thehindu.com": "The Hindu", "indianexpress.com": "The Indian Express",
             "aljazeera.com": "Al Jazeera", "npr.org": "NPR", "livemint.com": "Mint", "arstechnica.com": "Ars Technica",
             "theverge.com": "The Verge", "quantamagazine.org": "Quanta", "espncricinfo.com": "ESPNcricinfo", "cricinfo.com": "ESPNcricinfo", "msn.com": "MSN", "aeon.co": "Aeon",
             "bhaskar.com": "दैनिक भास्कर", "amarujala.com": "अमर उजाला", "livehindustan.com": "हिन्दुस्तान", "esakal.com": "सकाळ",
             "loksatta.com": "लोकसत्ता", "lokmat.com": "लोकमत", "pudhari.news": "पुढारी",
             "maharashtratimes.com": "महाराष्ट्र टाइम्स", "marathi.asianetnews.com": "Asianet मराठी", "news18marathi.com": "News18 मराठी", "marathi.abplive.com": "ABP माझा", "tv9marathi.com": "TV9 मराठी"}
    return known.get(host, host)


def read_feed(section, url, since):
    """The items of one feed that are new enough, best placed first."""
    parsed = feedparser.parse(get(url))
    items = []
    for place, e in enumerate(parsed.entries):
        stamp = e.get("published_parsed") or e.get("updated_parsed")
        title, link = plain(e.get("title")), e.get("link", "")
        if not (stamp and title and link):
            continue
        title = untag(title)
        when = dt.datetime(*stamp[:6], tzinfo=dt.timezone.utc)
        if when < since:
            continue
        real = urllib.parse.parse_qs(urllib.parse.urlparse(link).query).get("url")
        if "bing.com" in link and real:
            link = real[0]
        link = re.sub(r"[?#].*(at_medium|utm_|traffic_source).*$", "", link)
        if re.search(r"/(live|videos?|av|topic|sounds)/", link):
            continue
        blurb = re.sub(r"\s*(Read more|Continue reading).*$", "", plain(e.get("summary")))
        blurb = re.sub(r"\s*(The post .{5,200} (first )?appeared (first )?on .*|Read on Aeon)$", "", blurb)
        blurb = untag(blurb)
        if repeats(blurb, title):
            blurb = ""
        items.append({"section": section, "title": title, "link": link, "when": when.timestamp(), "blurb": blurb[:400],
                      "picture": picture_of(e), "place": place, "source": paper_name(link), "feed": url,
                      "text": max((c.get("value", "") for c in e.get("content", [])), key=len, default="")[:60000]})
    return items


def gather(cfg, since):
    jobs = []
    for s in cfg["section"]:
        jobs += [(s["name"], u) for u in s.get("feeds", [])]
        jobs += [(s["name"], "https://www.bing.com/news/search?format=rss&qft=interval%3d%228%22&q=" + urllib.parse.quote_plus(q))
                 for q in s.get("search", [])]
    old = json.loads(SEEN.read_text()) if SEEN.exists() else []
    wanted = set(jobs)
    # A feed that was taken out of paper.toml takes its stories with it.
    seen = {(i["section"], i["link"]): i for i in old if i["when"] >= since.timestamp() and (i["section"], i["feed"]) in wanted}
    failed = []
    with cf.ThreadPoolExecutor(12) as pool:
        runs = {pool.submit(read_feed, s, u, since): (s, u) for s, u in jobs}
        for run in cf.as_completed(runs):
            section, url = runs[run]
            try:
                items = run.result()
                log(f"  {len(items):4}  {section}: {url}")
                for i in items:
                    before = seen.get((section, i["link"]))
                    if before:  # keep the best place it ever had
                        i["place"] = min(i["place"], before["place"])
                    seen[(section, i["link"])] = i
            except Exception as why:
                failed.append(url)
                log(f"  FAILED {section}: {url} ({why})")
    if len(failed) == len(jobs):
        sys.exit("No source answered. The old paper is unchanged. Is the Mac online?")
    SEEN.write_text(json.dumps(list(seen.values())))
    return list(seen.values()), failed


def digest(today, days):
    """Wikipedia's current events, day by day: the memory of the whole week."""
    week = []

    def one(day):
        page = f"Portal:Current_events/{day.year}_{day:%B}_{day.day}"
        url = "https://en.wikipedia.org/w/index.php?action=raw&title=" + urllib.parse.quote(page)
        try:
            raw = get(url, keep_hours=1 if (today - day).days < 2 else 48).decode()
        except Exception as why:
            log(f"  no events for {day} ({why})")
            return None
        raw = re.sub(r"<!--.*?-->|<ref.*?</ref>", "", raw, flags=re.S)
        topics, topic = {}, "News"
        for line in raw.splitlines():
            head = re.match(r"\s*(?:;|''')\s*(.+?)(?:''')?\s*$", line)
            if head and not line.startswith("*"):
                topic = plain(head[1].replace("'''", ""))
                continue
            if not line.startswith("*") or not re.search(r"\[https?:", line):
                continue
            text = re.sub(r"\[https?:[^\]]*\]", "", line.lstrip("* "))
            text = re.sub(r"\[\[(?:[^|\]]*\|)?([^\]]*)\]\]", r"\1", text)
            text = plain(re.sub(r"\{\{.*?\}\}|'{2,}", "", text))
            text = re.sub(r"\s+([.,;])", r"\1", text)
            if len(text) > 40:
                topics.setdefault(topic, []).append(text)
        items = []  # one from each topic in turn, so that no topic fills the day
        while any(topics.values()):
            items += [{"topic": t, "text": v.pop(0)} for t, v in topics.items() if v]
        return {"day": f"{day:%A}", "date": f"{day.day} {day:%B}", "items": items} if items else None

    with cf.ThreadPoolExecutor(7) as pool:
        week = list(pool.map(one, [today - dt.timedelta(n) for n in range(days)]))
    return [d for d in week if d]


# ---- picking ------------------------------------------------------------------


def alike(a, b):
    both = len(a & b)
    return both >= 3 and both / min(len(a), len(b)) >= 0.45


def shares(cfg):
    """How many full stories each section gets, from the mix of languages."""
    mix, want = cfg["mix"], {}
    tongues = {s["language"] for s in cfg["section"]}
    whole = sum(mix.get(t, 0) for t in tongues) or 1
    for t in tongues:
        mine = [s for s in cfg["section"] if s["language"] == t]
        left = round(mix.get("stories", 20) * mix.get(t, 0) / whole)
        weight = sum(s.get("weight", 1) for s in mine)
        for s in mine:
            n = round(left * s.get("weight", 1) / weight)
            want[s["name"]] = max(1, n)
            left, weight = left - n, weight - s.get("weight", 1)
    return want


def local(section, text):
    return not section.get("about") or any(w in text for w in section["about"])


def pick(cfg, items, week):
    """Sections, each with its stories ranked. A story is printed once."""
    taste = cfg.get("taste", {})
    never = [w.lower() for w in taste.get("never", [])]
    more = [w.lower() for w in taste.get("more", [])]
    events = [words_of(i["text"]) for d in week for i in d["items"]]
    groups = []
    order = {s["name"]: n for n, s in enumerate(cfg["section"])}
    for i in sorted(items, key=lambda i: (i["place"], order[i["section"]], -i["when"])):
        low = i["title"].lower()
        if any(w in low for w in never) or len(i["title"]) < 20 or len(set(i["title"].split())) < 4:
            continue
        w = words_of(i["title"])
        group = next((g for g in groups if g["link"] == i["link"] or alike(g["words"], w)), None)
        if group:
            group["sources"].add(i["source"])
            continue
        groups.append({**i, "words": w, "sources": {i["source"]}})
    now = time.time()
    for g in groups:
        full = g["words"] | words_of(g["blurb"])
        g["score"] = (
            6 / (1 + g["place"] / 5)  # what its own editors put on top
            + 4 * (len(g["sources"]) - 1)  # what several papers carry
            + min(4, 1.5 * sum(len(e & full) >= 4 for e in events))  # what the week's record names
            + 5 * sum(w in g["title"].lower() for w in more)
            + (0.7 if g["picture"] else 0)
            - 0.15 * (now - g["when"]) / 86400
        )
    out, want = [], shares(cfg)
    for s in cfg["section"]:
        mine = sorted((g for g in groups if g["section"] == s["name"] and local(s, g["title"] + g["blurb"])), key=lambda g: -g["score"])
        out.append({"name": s["name"], "language": s["language"], "want": want[s["name"]], "pool": mine})
    return out


# ---- reading ------------------------------------------------------------------

JUNK = re.compile(
    r"^(- |Published|Read more|Also read|Read \||Subscribe|Sign up|Share|Follow |Listen|Click|Advertisement|Image source|"
    r"Getty|Story continues|This article|Related|Watch|This is a developing|More on|Media caption|Skip |Download|Copyright|©|\(?Edited by|"
    r"\(With inputs|Get in touch|You can also)|Read More|newsletter|WhatsApp channel|is a journalist|years of experience|"
    r"बीबीसी के लिए|बीबीसी न्यूज़|व्हाट्सऐप|फ़ॉलो|फॉलो कर|क्लिक कर|भी पढ़ें|भी पढ़िए|Esakal|Marathi news|हेही वाचा|आणखी वाचा|सब्सक्राइब|बीबीसीसाठी|इथे क्लिक|"
    r"cookies|JavaScript|All rights reserved|BBC is not responsible", re.I)


def paragraphs(g):
    link, title = g["link"], g["title"]
    try:
        page = get(link, keep_hours=72).decode("utf-8", "replace")
    except OSError:
        if not g.get("text"):
            raise
        page = "<html><body><article>" + g["text"] + "</article></body></html>"  # the feed carried the story itself
    found = trafilatura.bare_extraction(page, url=link, include_comments=False, include_tables=False,
                                         favor_precision=True, with_metadata=True)
    if not found or not found.text:
        return [], ""
    kept, seen = [], {title.lower()}
    for p in found.text.split("\n"):
        p = untag(plain(p.replace("<", "‹")))
        if len(p) < 45 or JUNK.search(p) or p.lower() in seen or repeats(p, title) or p[-1] not in ".?!।|\"'”’)":
            continue
        seen.add(p.lower())
        kept.append(p)
    if re.search(r"(…|\.\.\.)$", title):  # a search cuts long titles; the page has the whole one
        start = title.rstrip("….  ")
        heads = [untag(plain(h)) for h in re.findall(r"<h1[^>]*>(.*?)</h1>", page, re.S) + [found.title or ""]]
        g["title"] = next((h for h in heads if h.startswith(start[:15])), start)
    return kept, found.image or ""


def picture(url, name, wide=1260):
    """A photograph made for e-ink: gray, a full range of tones, crisp edges."""
    try:
        im = Image.open(io.BytesIO(get(url, keep_hours=200)))
        im = im.convert("RGBA")
        im = Image.alpha_composite(Image.new("RGBA", im.size, "white"), im).convert("L")
        if im.width < 400:
            return ""
        im = ImageOps.fit(im, (wide, wide * 9 // 16), Image.LANCZOS, centering=(0.5, 0.35))
        im = ImageOps.autocontrast(im, cutoff=(1, 1))
        im = ImageEnhance.Brightness(ImageEnhance.Contrast(im).enhance(1.08)).enhance(1.08)
        im = ImageEnhance.Sharpness(im).enhance(1.6)
        im.save(OUT / "set" / name, quality=88)
        return "set/" + name
    except Exception as why:
        log(f"  no picture ({why}): {url}")
        return ""


def write_story(g, limit, zone):
    try:
        body, image = paragraphs(g)
    except Exception as why:
        log(f"  unreadable ({why}): {g['link']}")
        return None
    if sum(len(p.split()) for p in body) < 90:
        return None
    cut, count = [], 0
    for p in body:
        if cut and count + len(p.split()) > limit:
            break
        cut.append(p)
        count += len(p.split())
    url = g["picture"] or image
    name = hashlib.sha1(g["link"].encode()).hexdigest()[:12] + ".jpg"
    blurb = g["blurb"]
    if blurb and body[0].lower().startswith(blurb.lower()[:40].rstrip(".")):
        blurb = ""  # the story opens with it anyway
    return {**short(g, zone), "deck": blurb if len(blurb) < 260 else "", "body": cut, "cut": len(cut) < len(body), "link": g["link"],
            "picture": picture(url, name) if url else "", "score": g["score"]}


def short(g, zone):
    when = dt.datetime.fromtimestamp(g["when"], zone)
    blurb = g["blurb"]
    if len(blurb) > 230:
        blurb = blurb[:230].rsplit(" ", 1)[0].rstrip(",;:") + "…"
    return {"title": g["title"], "blurb": blurb, "source": g["source"], "when": f"{when:%A}"}


def stems(text):
    """Words without their endings: पुण्यात and पुण्यातील are one."""
    return {w[:4] if DEVANAGARI.match(w) else w[:6] for w in words_of(text)}


def same_event(a, b):
    """Two papers on one event: their openings share much of their words."""
    # Measured on a real week: whole stories on one event share 0.27 and more,
    # others under 0.2; headlines with summaries 0.36 and more, others under 0.32.
    share = 0.24 if a.get("body") and b.get("body") else 0.35
    a, b = (stems(x["title"] + " " + x["blurb"] + " " + " ".join(" ".join(x.get("body", [])).split()[:120])) for x in (a, b))
    return len(a & b) >= share * min(len(a), len(b))


def read(sections, cfg, zone):
    limit = cfg.get("style", {}).get("words_per_story", 520)
    done = []
    with cf.ThreadPoolExecutor(10) as pool:
        for s in sections:  # read a few more than needed: some cannot be read
            s["runs"] = [(g, pool.submit(write_story, g, limit, zone)) for g in s["pool"][: s["want"] * 3 + 3]]
        for s in sections:
            stories = []
            left = []
            for g, run in s["runs"]:
                story = run.result() if len(stories) < s["want"] else None
                if story and any(same_event(story, x) for x in stories):
                    continue
                if story:
                    stories.append(story)
                else:
                    left.append(g)
            left += s["pool"][len(s["runs"]):]
            briefs = []
            for g in left[:60]:
                if len(briefs) < 25 and not any(same_event(g, x) for x in stories + briefs):
                    briefs.append(short(g, zone))
            if stories:
                done.append({"name": s["name"], "language": s["language"], "stories": stories, "briefs": briefs})
            else:
                log(f"  no readable story for {s['name']}; the section is left out")
    return done


COMMON = set(
    "one two three four five six seven eight nine ten people killed kill kills injured injuring dead died death toll wounded "
    "attack attacks strike strikes police government president minister prime former including country state states united "
    "national district city local world million billion december january during between following against near".split())


def refer(week, sections):
    """Where the week's record tells of a story printed inside, name it."""
    printed = [(s["title"], words_of(s["title"]), words_of(s["title"] + " " + " ".join(s["body"][:2])))
               for x in sections for s in x["stories"]]
    for item in (i for d in week for i in d["items"]):
        # Words of any bad news do not make two stories one; names do.
        w = words_of(item["text"]) - COMMON
        near = [(len(w & full), title) for title, head, full in printed if len(w & head) >= 2 and len(w & full) >= 4]
        if near:
            item["see"] = max(near)[1]


# ---- extras -------------------------------------------------------------------

SKY = {0: "Clear", 1: "Mostly clear", 2: "Partly cloudy", 3: "Cloudy", 45: "Fog", 48: "Fog", 51: "Drizzle", 53: "Drizzle",
       55: "Drizzle", 61: "Light rain", 63: "Rain", 65: "Heavy rain", 71: "Light snow", 73: "Snow", 75: "Heavy snow",
       80: "Showers", 81: "Showers", 82: "Heavy showers", 95: "Thunderstorms", 96: "Hail", 99: "Hail"}


def weather(w):
    url = (f"https://api.open-meteo.com/v1/forecast?latitude={w['latitude']}&longitude={w['longitude']}"
           "&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=7")
    d = json.loads(get(url, keep_hours=1))["daily"]
    return {"city": w["city"], "days": [
        {"day": f"{dt.date.fromisoformat(t):%a}", "sky": SKY.get(c, "Mixed"), "high": round(a), "low": round(b)}
        for t, c, a, b in zip(d["time"], d["weather_code"], d["temperature_2m_max"], d["temperature_2m_min"])]}


def comic():
    c = json.loads(get("https://xkcd.com/info.0.json", keep_hours=6))
    im = Image.open(io.BytesIO(get(c["img"], keep_hours=200))).convert("RGBA")
    im = Image.alpha_composite(Image.new("RGBA", im.size, "white"), im).convert("L")
    im.save(OUT / "set" / "comic.png")
    return {"title": c["title"], "alt": c["alt"], "number": c["num"], "picture": "set/comic.png", "tall": im.height / im.width}


def sudoku(seed, clues=32):
    """The same puzzle all week long, with exactly one solution."""
    rnd = random.Random(seed)

    def options(g, i):
        r, c = divmod(i, 9)
        near = {g[r * 9 + k] for k in range(9)} | {g[k * 9 + c] for k in range(9)}
        near |= {g[(r // 3 * 3 + a) * 9 + c // 3 * 3 + b] for a in range(3) for b in range(3)}
        return [n for n in range(1, 10) if n not in near]

    def solve(g, most):
        """Counts solutions up to most; leaves the last one found in g if most is 1."""
        empty = [(len(o), i, o) for i in range(81) if not g[i] for o in [options(g, i)]]
        if not empty:
            return 1
        _, i, opts = min(empty)
        rnd.shuffle(opts)
        n = 0
        for v in opts:
            g[i] = v
            n += solve(g, most - n)
            if n >= most:
                if most > 1:
                    g[i] = 0
                return n
        g[i] = 0
        return n

    full = [0] * 81
    solve(full, 1)
    puzzle = full[:]
    for i in rnd.sample(range(81), 81):
        if sum(map(bool, puzzle)) <= clues:
            break
        keep, puzzle[i] = puzzle[i], 0
        if solve(puzzle[:], 2) != 1:
            puzzle[i] = keep
    return {"puzzle": puzzle, "answer": full}


def attempt(what, make):
    try:
        return make()
    except Exception as why:
        log(f"  left out: {what} ({why})")
        return None


def tell_tablet(file):
    """Over USB: which file is the paper, and how to ask this computer for it."""
    ours = OUT / "tablet.json"
    to = json.loads(ours.read_text()) if ours.exists() else {"token": secrets.token_hex(16), "port": 8777}
    ours.write_text(json.dumps(to))
    ours.chmod(0o600)
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        try:
            s.connect(("192.0.2.1", 9))  # sends nothing; names the address the network knows us by
            host = s.getsockname()[0]
        except OSError:
            host = None
    conf = json.dumps({"file": file, "token": to["token"], "port": to["port"], "host": host}, ensure_ascii=False)
    done = subprocess.run(
        ["ssh", "-i", str(Path.home() / ".ssh/remarkable"), "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes",
         "-o", "ConnectTimeout=5", "root@10.11.99.1",
         "umask 077 && cd /home/root/folio && cat > paper.json.part && mv paper.json.part paper.json"],
        input=conf.encode())
    if done.returncode:
        log("The tablet has the paper, but not where to ask for the next one.")


# ---- printing -----------------------------------------------------------------


def main():
    ap = argparse.ArgumentParser(description="Print the week's news as one newspaper and put it on the reMarkable.")
    ap.add_argument("--no-send", action="store_true", help="make the PDF only; leave the tablet alone")
    ap.add_argument("--layout-only", action="store_true", help="set the last gathered news again (for work on paper.typ)")
    ap.add_argument("--open", action="store_true", help="open the PDF on this computer")
    args = ap.parse_args()
    start = time.time()
    cfg = tomllib.loads((HERE / "paper.toml").read_text())
    paper, extras = cfg["paper"], cfg.get("extras", {})
    for d in (CACHE, OUT / "set"):
        d.mkdir(parents=True, exist_ok=True)
    data = OUT / "paper.json"

    if not args.layout_only:
        for f in CACHE.iterdir():
            if time.time() - f.stat().st_mtime > 9 * 86400:
                f.unlink()
        zone = zoneinfo.ZoneInfo(paper.get("timezone", "UTC"))
        now = dt.datetime.now(zone)
        days = paper.get("days", 7)
        log("Gathering")
        items, failed = gather(cfg, now - dt.timedelta(days))
        week = digest(now.date(), days)
        log(f"Reading ({len(items)} headlines this week)")
        for f in (OUT / "set").iterdir():
            f.unlink()
        sections = read(pick(cfg, items, week), cfg, zone)
        if not sections:
            sys.exit("Nothing could be read. The old paper is unchanged.")
        refer(week, sections)
        year, number, _ = now.isocalendar()
        first = now.date() - dt.timedelta(days - 1)
        data.write_text(json.dumps({
            "name": paper["name"], "motto": paper.get("motto", ""),
            "date": f"{now:%A}, {now.day} {now:%B %Y}", "printed": f"{now:%H:%M}", "issue": f"Week {number}, {year}",
            "span": f"{first.day} {first:%B} to {now.day} {now:%B}",
            "sections": sections,
            "week": week if extras.get("week_in_brief") else [],
            "weather": attempt("weather", lambda: weather(cfg["weather"])) if "weather" in cfg else None,
            "comic": attempt("comic", comic) if extras.get("comic") else None,
            "sudoku": sudoku(f"{year}-{number}") if extras.get("sudoku") else None,
            "sources": sorted({s["source"] for x in sections for s in x["stories"] + x["briefs"]}),
            "headlines": len(items),
        }, ensure_ascii=False, indent=1))
        told = {}
        for x in sections:
            told[x["language"]] = told.get(x["language"], 0) + len(x["stories"])
        log("Mix: " + ", ".join(f"{t} {n} stories ({100 * n // sum(told.values())}%)" for t, n in told.items()))
        if failed:
            log(f"{len(failed)} source(s) failed and were skipped.")

    log("Setting")
    # From paper.toml each time, so that new sizes need no new news.
    page = json.loads(data.read_text()) | {"sizes": cfg.get("style", {}).get("sizes", [10.5, 12.5, 16])}
    data.write_text(json.dumps(page, ensure_ascii=False, indent=1))
    pdf = OUT / paper["file"]
    typ = OUT / "paper.typ"  # beside the data and pictures it reads
    typ.write_text((HERE / "paper.typ").read_text())
    fresh = pdf.with_name("." + pdf.name)
    typst.compile(typ, output=fresh, root=OUT, font_paths=[HERE / "fonts", HERE.parent / "assets" / "fonts"], ignore_system_fonts=True)
    os.replace(fresh, pdf)
    log(f"Printed {pdf} in {time.time() - start:.0f} s")

    if args.open:
        subprocess.run(["open", str(pdf)])
    if not args.no_send:
        sent = subprocess.run([str(HERE.parent / "remarkable/scripts/add-books.sh"), "--replace", str(pdf)])
        if sent.returncode:
            sys.exit("The paper is made, but not on the tablet. Plug it in with USB, wake it, and run: ./newspaper/refresh")
        tell_tablet(paper["file"])


if __name__ == "__main__":
    main()
