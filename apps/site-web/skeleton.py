"""Loading skeleton for /u/*: the profile's real markup with blank text, so it takes the same
space. app.js replaces all of it; static/assets/skel.js picks the view before first paint."""


def sk(text):
    return f'<span class="sk">{text}</span>'


def card(title, body, right="", cls="", cid=""):
    more = f'<span class="more">{right}</span>' if right else ""
    ident = f' id="{cid}"' if cid else ""
    return f'<section class="card sx{" " + cls if cls else ""}"{ident}><div class="ch"><h2>{sk(title)}</h2>{more}</div>{body}</section>'


def kv(rows):
    return "".join(f"<div><dt>{sk(k)}</dt><dd>{sk(v)}</dd></div>" for k, v in rows)


def seg(*labels):
    return '<div class="seg">' + "".join(f'<button type="button" class="sk" tabindex="-1">{x}</button>' for x in labels) + "</div>"


GAME = '<span class="gi ic sk"></span><a class="sk">Game name here</a>'

MP_ROW = (f'<tr class="mp-row"><td class="rk">{sk("00")}</td><td class="g">{GAME}<span class="mp-sub">{sk("00 h · past 7 days · 00 Dec")}</span></td>'
          f'<td class="bar"><div class="hb"></div></td><td class="n mp-week">{sk("0.0 h")}</td><td class="n mp-tot">{sk("000 h")}</td><td class="n mp-last">{sk("00 Dec")}</td></tr>')

MOST_PLAYED = card("Most played",
                   '<table class="gt mp-table"><thead><tr><th class="rk">#</th><th>Game</th><th class="bar">Relative activity</th><th class="n">Past 7 days</th><th class="n">Total</th><th class="n">Last played</th></tr></thead>'
                   f'<tbody>{MP_ROW * 8}</tbody><tfoot><tr><td colspan="3">{sk("Across all 000 games")}</td><td class="n">{sk("00.0 h")}</td><td class="n">{sk("0,000 h")}</td><td></td></tr></tfoot></table>',
                   f'<div class="mp-head"><div class="seg mp-seg"><button type="button" class="sk" tabindex="-1">All time</button><button type="button" class="sk" tabindex="-1">Past 7 days</button></div><a class="more">{sk("All 000 games →")}</a></div>', "mp")

WEEK = card("Past 7 days",
            '<div class="weekbars"><div class="bars">' + f'<div class="d"><span class="v">{sk("0.0")}</span><i class="b" style="height:40px"></i></div>' * 7 +
            '</div><div class="dl7">' + f'<span>{sk("DAY")}</span>' * 7 + "</div></div>",
            f'<span class="sub2">{sk("Thu 00 Dec – Wed 00 Dec · 00.0 h")}</span>', "week")

WOW = card("WoW characters",
           '<div class="wcs">' + "".join(f'<div class="wc wc-compact"><div class="wc-p"><span class="wc-ini sk"></span></div><div class="wc-t"><div class="wc-n">{sk("Character name")}</div>'
                                  f'<div class="wc-meta">{sk("Level 00 Class")}</div><div class="wc-foot"><span class="wc-fac">{sk("Alliance")}</span></div>{guild}</div><span class="pv sk">PvP</span></div>' for guild in ("", "", f'<div class="wc-g">{sk("Guild name")}</div>', "", f'<div class="wc-g">{sk("Guild name")}</div>', "")) + "</div>",
           f'<div class="wow-head">{seg("Retail", "Forever")} <a class="wow-all">{sk("View all 00 →")}</a></div>', "wow")

MILESTONES = card("Milestones",
                  '<div class="msbar"></div><div class="msgrid">' + "".join(
                      f'<div class="ms{" ms-desk" if i > 2 else ""}"><span class="emb sk"></span><div class="mt"><span class="tier">{sk("Gold")}</span><b>{sk("Milestone name")}</b><span>{sk("000 hours")}</span></div></div>' for i in range(6)) +
                  f'</div><div class="nextms"><span>{sk("Next up")}</span><b>{sk("00000h")}</b><span class="num">{sk("00,000 / 00,000 hours")}</span><div class="hb"></div><span class="num">{sk("00%")}</span></div><a class="ms-all-m">{sk("All milestones →")}</a>',
                  f'<span class="sub2">{sk("00 of 00 earned")}</span><a>{sk("All milestones →")}</a>', "mssc")

ABOUT = card("About player", f'<p class="bio">{sk("Stuff about me")}</p><dl class="kv">{kv([("Age", "00"), ("Style", "Player style"), ("Main game", "Game name here"), ("Location", "Country")])}</dl>', cls="about")
PREFS = card("Gaming preferences", f'<dl class="kv">{kv([("Genres", "Genre, Genre, Genre"), ("Usually on", "Anytime"), ("Voice chat", "Voice chat"), ("Region", "Region name")])}</dl>', cls="gprefs")


def activity(days, cls_more=True):
    row = f'<div class="day ma-day">{sk("Weekday")}</div><div class="ai ma-row"><span class="gi ic sk"></span><span>{sk("Played Game name")}</span><span class="t num">{sk("0 h 00 min")}</span></div>'
    return card("Recent activity", f'<div class="act mact">{row * days}</div>', f'<a>{sk("See more →")}</a>' if cls_more else "", "activity")


def friends(n):
    row = f'<div class="fr"><a><span class="fav sk"></span></a><a>{sk("Friend name")}</a><span class="st">{sk("Offline")}</span></div>'
    return card("Friends", f"<div>{row * n}</div>", sk("0"), cid="friends")


RIG = ('<section class="wrap rigbar card" data-pane="overview" data-skrig aria-hidden="true">' +
       card("Gaming rig", '<dl class="rig2">' + kv([("Processor", "Processor name"), ("Video card", "Card name"), ("Memory", "00 GB"), ("Storage", "Drive sizes"), ("Monitor", "Monitor name"), ("Operating system", "Windows 00")]) + "</dl>") +
       "</section>")

GAME_ROW = f'<tr><td><span class="gico"><span class="gi ic sk"></span></span><a class="sk">Game name here</a></td><td class="n">{sk("0.0 h")}</td><td class="n">{sk("000 hours")}</td><td class="n hide-sm">{sk("00 Dec")}</td></tr>'
GAMES = card("Games",
             f'<div class="gtb"><div class="search"><input class="t" disabled tabindex="-1" aria-hidden="true"></div><span class="seg"><button type="button" class="btn sm" tabindex="-1">{sk("All games")}</button><button type="button" class="btn sm" tabindex="-1">{sk("Played in the past 7 days")}</button></span><span class="mut">{sk("000 games shown")}</span></div>'
             '<table class="gt" style="width:100%;border-collapse:collapse"><thead><tr><th>Game</th><th class="n">Past 7 days</th><th class="n">Total</th><th class="n hide-sm">Last played</th></tr></thead>'
             f'<tbody>{GAME_ROW * 15}</tbody><tfoot><tr class="tot"><td>{sk("Overall hours")}</td><td class="n">{sk("0.0 h")}</td><td class="n">{sk("0,000 hours")}</td><td class="hide-sm"></td></tr></tfoot></table>', cid="games")

STATS = "".join(f"<div><b>{n}</b><span>{sk(label)}</span></div>" for n, label in ((sk('0,000<small class="hrs-suf">hrs</small>'), "Total hours"), (sk("00.0"), "Past 7 days"), (sk("000"), "Games")))
TABS = "".join(f'<a data-ptab="{x.lower()}"{" class=on" if x == "Overview" else ""}>{sk(x)}</a>' for x in ("Overview", "Games", "Milestones", "Activity", "Friends", "Media"))
ICONS = '<div class="conn-icons">' + '<div class="conn-ico-wrap"><button type="button" class="conn-ico sk" tabindex="-1"><svg viewBox="0 0 24 24" width="20" height="20"></svg></button></div>' * 3 + "</div>"


def pane(name, body, tag="div", cls="col-main"):
    hidden = "" if name == "overview" else " hidden"
    return f'<{tag} class="{cls}" data-pane="{name}"{hidden}>{body}</{tag}>'


PROFILE_SKELETON = (
    '<div class="profile skel" data-skel aria-busy="true"><span class="sk-sr">Loading…</span>'
    '<section class="pbanner" aria-hidden="true"><div class="art"></div><div class="fd"></div><div class="grain"></div><div class="wrap"><div class="pid">'
    '<div class="av big"><span class="av sk"></span></div>'
    f'<div class="pinfo"><h1><span class="pname sk">Player name</span> <small class="sk">@player</small></h1><div class="status hero-status">{sk("Offline now")}</div>'
    f'<div class="meta">{sk("Member since 00 Month 0000 · 0 friends")}</div>{ICONS}</div>'
    f'<div class="pright"><div class="pacts"><span class="btn sk">Add friend</span> <span class="btn sk">Share</span></div><div class="pstats">{STATS}</div></div></div>'
    f'<div class="stabs-wrap"><nav class="stabs">{TABS}</nav></div></div></section>'
    '<div class="wrap pbody" data-ptabs aria-hidden="true">'
    + pane("overview", MOST_PLAYED + WEEK + WOW + MILESTONES)
    + pane("overview", ABOUT + PREFS + activity(6) + friends(2), "aside", "col-side")
    + pane("games", GAMES)
    + pane("activity", activity(18, False))
    + pane("friends", friends(3))
    + pane("media", card("Miniprofile", '<div class="body mp mpv"><div class="sk" style="width:460px;max-width:100%;aspect-ratio:460/100"></div></div>', f'<a>{sk("Media & signatures »")}</a>'))
    + "</div>" + RIG + "</div>"
)
