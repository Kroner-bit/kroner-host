# Backtest rendszer — architektúra terv

> Cél: **event-driven backtest motor** a Kroner Host plugin-ökoszisztémájában,
> piaci adatbázissal, Python stratégia-SDK-val, és később **MT5 live futtatással**
> úgy, hogy ugyanaz a stratégia-kód fut backtestben és live-ban (1:1 kompatibilitás).

---

## 1. Alapelv: a stratégia sosem tudja, hol fut

A 1:1 live/backtest kompatibilitás kulcsa egyetlen szabály:

**A stratégia nem beszél brokerrel és nem olvas közvetlenül adatot. Csak eseményeket kap, és egy absztrakt kontextuson (`StrategyContext`) keresztül dönt.**

Két port definiálunk, amit a motor két oldalra implementál:

| Port | Backtest oldala | Live oldala (később) |
|---|---|---|
| **Feed** — piaci adat | Rust engine historikus replay | MT5 bridge élő tick/bar stream |
| **Gateway** — orders, pozíció, account | Broker szimulátor (fill modellek) | MT5 order router |

A stratégia-kódban **semmi** `if backtest:` ág. A mód a gateway-be van kapszulázva.
Ehhez kell, hogy az esemény-séma és a gateway API teljesen azonos legyen a két
oldalon — ezért az eseménytípusokat a **közös SDK-ban** definiáljuk, nem a motorban.

---

## 2. Nagy architektúra

```
┌─────────────────────────────────────────────────────────────────┐
│  Kroner Host (egui kernel)                                      │
│  busz, dock, plugin-folyamatok — ez már megvan                  │
└────────────┬───────────────────────────────┬────────────────────┘
             │ busz topicok                  │ busz topicok
┌────────────▼────────────┐   ┌──────────────▼──────────────────┐
│ backtest_core (Rust)    │   │ data_hub (Rust)                 │
│ - event loop / replay   │   │ - ingest (CSV, MT5 export, API) │
│ - broker szimulátor     │   │ - katalógus, validálás          │
│ - portfólió, metrics    │   └──────────────┬──────────────────┘
│ - PyO3 strategy host    │                  │
└──────┬───────────┬──────┘                  ▼
       │           │              ┌─────────────────────┐
       │           └──────────────►│ Parquet + DuckDB    │
       │                          │ (piaci adat DB)     │
       ▼                          └─────────────────────┘
┌──────────────────────┐
│ Python stratégia     │   ← PyO3 embed: a Rust loop hívja
│ (Strategy osztály)   │     a callbackeket, nincs IPC sorosítás
└──────────────────────┘

KÉSŐBB (fázis 3) — az MT5 API hivatalosan csak Python
(`MetaTrader5` package), ezért a bridge Python folyamat,
a Rust oldal csak busz-adapter:
┌──────────────────────────────────────┐
│ mt5_bridge (Python + Rust adapter)   │ ← élő feed + order gateway,
│  - Python: MetaTrader5 pkg           │   ugyanarra a sémára pubsubol,
│  - Rust adapter: IPC ↔ busz          │   mint a backtest_core
└──────────────────────────────────────┘
```

Minden a meglévő busz-architektúrára megy: a `backtest_core`, a `data_hub` és a
későbbi `mt5_bridge` külön folyamatok (process-izoláció, ahogy a plugin_runner
már csinálja), a stratégia-kód viszont **nem** külön Python process JSON IPC-vel,
hanem a Rust motorba van ágyazva (lásd 4. fejezet).

---

## 3. Piaci adat réteg (data_hub + DB)

### Tárolás: Parquet fájlok + DuckDB mint query engine

Miért nem monolitikus SQLite/Postgres a barokk mennyiséghez:

- Parquet: tömör, columnar, mmap-olható, a Rust motor (Arrow) villámgyorsan olvassa.
- DuckDB: a katalógushoz és analitikus lekérdezésekhez (pl. "mutasd a hiányzó
  gyertyákat"), és közvetlenül olvassa a parquet fájlokat, nincs import.
- Zero-config, nem kell szerver — passzol a host jelenlegi filozófiájához.

```
data/
├── catalog.duckdb              # metaadat: instrument, dataset, integritás
└── market/
    └── EURUSD/
        └── bar/
            └── m5/
                └── 2024-01.parquet, 2024-02.parquet, ...
        └── tick/
            └── 2024-01.parquet, ...
```

### Katalógus sémája (catalog.duckdb)

- `instrument`: symbol, broker_id, asset_class, tick_size, lot_size, margin_rate,
  trading_calendar / session időzóna (MT5-nél kritikus!)
- `dataset`: instrument_id, kind (`bar`/`tick`), timeframe, forrás, betöltés dátuma,
  min/max ts, row count, checksum → így tudja a motor, mi áll rendelkezésre.
- `gap_report`: az ingest futta integritás-ellenőrzés eredménye (hiányzó gyertyák).

### Ingest pluginek (data_hub-on belül, mind buszra pubsubol)

1. **CSV import** — rugalám oszlop-mapperrel (MI time, format detektálás).
2. **MT5 history downloader** — a `MetaTrader5` Python package felhasználóval
   (Windows-only; a host már win32). Ez azonnal 90%-os kódújrahasznosítás a
   későbbi live bridge-hez: ugyanaz a symbol-map és timezóna-logika.
3. **API ingest** — később (Binance, Dukascopy stb.), pluginként bővül.

**Időzóna-szabály: minden DB-ben UTC, egyedileg nanosecond precision timestamp.**
A broker/locale-specifikus eltérést (MT5 server time!) csak az ingest/bridge réteg
konvertálja. Ez a leggyakoribb backtest-vs-live eltérés forrása, itt öljük meg.

---

## 4. Event-driven motor (backtest_core, Rust)

### Esemény-modell (közös séma, SDK-ban definiálva)

```
MarketEvent   { ts, kind: Bar | Tick, symbol, data }
SignalEvent   (belső: stratégia döntés)
OrderEvent    { ts, id, symbol, side, qty, type, status: Submitted|Filled|Rejected|Cancelled }
FillEvent     { ts, order_id, symbol, side, qty, price, commission, slippage }
AccountEvent  { ts, equity, balance, margin_used, positions_snapshot }
```

Ugyanezek a topicok mennek a buszra (`market.bar`, `order.filled`, `account.snapshot`),
így a meglévő UI pluginek (Bus Graph, jövőbeli equity panel) azonnal látják.

### Fő loop (determinista, egyszálú event dispatch)

```
1. K-way merge az adatfolyamokból (BinaryHeap: minden (symbol, timeframe)
   saját olvasója Arrow batch-ekből adja a következő eventet)
2. A következő event (legkisebb ts) → time cursor lép
3. Broker állapot frissítés (pending order fill check, margin, stop/TP)
4. Strategy callback hívás (on_bar / on_tick / on_order / on_fill)
5. A callback során gyűjtött order requestek feldolgozása
   (fill policy szerint: next-bar-open default → nincs lookahead!)
6. Mark-to-market, equity event
7. Amíg van event: vissza az 1. pontra
```

**Lookahead-védelem a nyelvben:** a `ctx` csak azokat az adatokat engedi elérni,
melyek `ts <= current_event_ts` (history slice immutabilis snapshot). A stratégia
fizikailag nem tud jövőbeli gyertyát kérni.

### Broker szimulátor (plugabilis fill modellek)

- `NextBarOpenFill` (default, konzervatív)
- `SameBarFill` (backtest gyors prototípushoz, dokumentált bias)
- `TickFill` — tick adatnál spread/kötet alapú
- commissionek: fix / bps / per-lot; slippage: fix / arányos; margin + margin call

### Portfólió és metrics

Account/position ledger eseményekből épül (event-sourcing: a fills-ekből mindig
újrakonstruálható az egész eredmény — replay és audit célra is).
Metrics: equity curve, Sharpe, Sortino, max DD, win rate, profit factor, trade lista
→ kiírás parquetbe (`runs/{run_id}/...`), a panel pluginek ezt olvassák.

---

## 5. Python stratégia réteg — két mód

### Mód A: **PyO3 embed (ajánlott, gyors)**

A `backtest_core`-ba ágyazott CPython (PyO3) futtaja a stratégiát. A Rust loop
közvetlenül hívja a Python callbackeket — nincs JSON sorosítás per esemény.

- Bar-alapú stratégiákhoz bőven elég gyors (100k+ bar/s reális).
- Panic/timeout védve: a PyO3 hívás catch-eli a Python exceptiont, a motor
  run-level hibát pubsubol, nem omlik össze.
- Indikátorok: a stratégia Numpy/Pandas-szal dolgozhat szabadon a warmupban,
  per-bar logikában pedig egyszerű O(1) state.

### Mód B: JSON IPC (a meglévő Kroner Python plugin út)

Ugyanaz a `Strategy` osztály, de külön Python process, stdin/stdout JSON.
Lassabb (szerializálás), de debugolhatóbb és néha kényelmesebb (matplotlib,
saját venv). **A SDK-nak támogatnia kell mindkettőt** — a `Strategy` osztály
ugyanaz, csak a futtató mód más.

### SDK (`kroner-strategy` pip package / PyPI majd)

```python
from kroner_strategy import Strategy, Context, Bar, Order

class SmaCross(Strategy):
    config = {"fast": int, "slow": int}   # param gridhez

    def on_start(self, ctx: Context): ...
    def on_bar(self, ctx: Context, bar: Bar):
        fast = ctx.indicator.sma(bar.symbol, "close", self.config["fast"])
        ...
        ctx.buy(symbol, qty, type="market")   # gateway-re megy, motor dönt
        # ctx.position(symbol), ctx.account(), ctx.log(), ctx.history(...)

    def on_order(self, ctx, order: OrderEvent): ...
    def on_fill(self, ctx, fill: FillEvent): ...
    def on_stop(self, ctx): ...
```

A `Context` metódusai a gateway portra mennek — ugyanez az osztály élőben fut,
mikor a `Context` mögött az MT5 router lesz.

### Paraméter-optimalizálás (fázis 2)

Walk-forward + grid: minden kombináció külön worker process (Rust engine + embed
Python), a host process_explorere látja őket. Eredmények `runs/` alá aggregálva.

---

## 6. MT5 live bridge (fázis 3) — ugyanarra a portra

**Fontos korlát:** a MetaTrader 5 hivatalos API (`MetaTrader5` Python package)
**csak Pythonból elérhető**. Nincs támogatott natív C API, ezért a bridge-t
NE próbáljuk Rust DLL-be tenni. Ehelyett a Kroner meglévő Python-plugin
modelljét használjuk (külön Python process + JSON IPC), és elé teszünk egy
vékony Rust adaptert, ami IPC-t buszra fordít.

```
MT5 terminál (Demo/Paper először!)
    │ MetaTrader5 python package
    ▼
mt5_bridge_py (Python process)   ← Ez a tényleges MT5 csatlakozó
    │ JSON IPC (a meglévő Kroner Python-plugin protokoll)
    ▼
mt5_bridge_adapter (vékony Rust plugin, DLL)
    │ fordítja: IPC üzenetek ↔ busz topicok
    ▼
busz ──► strategy host (UGYANAZ a callback hívás, mint backtestben)
    ▲
    └── gateway hívások (ctx.buy → busz → adapter → py → MT5 OrderSend)
```

**Miért így, és nem "egész bridge Pythonban":**

- A Python folyamat **csak I/O-adapter**: adatot olvas MT5-ből és ordert küld
  neki, de a stratégia-kód továbbra is a Rust strategy hostban fut (PyO3),
  ugyanazzal a callback-hívás-sémával, mint backtestben.
- Ez a legfontosabb az 1:1 kompatibilitáshoz: **a stratégia-oldal nem változik
  semmit** a live-ra váltáskor, csak a feed és a gateway forrása cserélődik.
- Ha a teljes bridge (stratégiával együtt) Pythonban futna, az eltérne a
  backtest motorjától → pont az a kettősség jönne vissza, amit el akarunk kerülni.
- A Kroner Python IPC infra már kész és bevált (stdin/stdout JSON sorok).

**Latencia:** az IPC + busz út a nem-HFT kereskedéshez (bar-alapú, másodperces
slack) teljesen elég. Ultra-low-latency (tick-scalping, ms-szintű) célnál ezt
nyitott kérdésként kezeljük — de a gateway-port abban is segít (pl. az adapter
később kaphat direkt order-pass-through gyorsabb útvonalat).

**Fázis 3a: paper/demo** (MT5 demo account, élő adat, valódi order flow risk
nélkül). Csak utána **3b: live**. Live-nál a "loop" az élő event stream, nem
replay — de a state machine (order lifecycle, portfolio) **ugyanaz a kód**,
mert a backtest_core-ból kiemelt broker/portfolio crate (`kroner_execution`)
mindkét oldalt használja.

### A bridge feladatai

- **Feed side**: quote/bar stream → `market.tick` / `market.bar` busz topicokra
  (UTC konvertálással — MT5 server time ≠ UTC, pontosan ugyanaz a kód, amit a
  data_hub ingest írt; ezért is érdemes az ingestet MT5 history-val kezdeni).
- **Gateway side**: buszról érkező order requestek → MT5 OrderSend; MT5 order
  state visszacsatolás → `order.*` topicok (Filled/Rejected/Cancelled/Partial).
- **Reconnect/gap**: újracsatlakozáskor a hiányzó barokat a data_hub/Parquet-ból
  kötegti vissza (backfill), hogy a stratégia ne maradjon event nélkül.
- **State persistence**: minden élő fill/equity event persistálva → replay/audit.

### Az MT5 API pontos képességei — mi fut API-ból, mi kér terminál GUI-t

**Alapelv:** a `MetaTrader5` Python package **nem önálló kereskedő-kliens**, hanem
a terminálhoz (terminal64.exe) csatlakozó wrapper. A terminálnak **telepítve és
futva kell lennie ugyanazon a Windows gépen**, ahol a bridge fut.

**Kapcsolódás (`initialize`):**

- Ha a terminál már fut → rácsatlakozik; ha nem → **elindítja**, és megjelenik az
  ablaka (minimalizálható, futni háttérben is fut, de GUI session kell neki).
- `initialize(path=..., login=..., password=..., server=...)` — a `path` mondja
  meg, **melyik termináltelepítést** (≈ melyik céghez tartozó klienst) célozzuk.

**A cég/szerver kérdés (pontosan, ahogy írtad):**

- API-ból **nincs broker-keresés**. Nincs "listázd ki a cégeket" hívás.
- A `server` string csak akkor működik, ha az adott termináltelepítés már
  **ismeri** azt a szervert. Ez háromféleképpen jön létre:
  1. a broker **telepítője** beírta a szerverlistába (leggyakoribb — ezért
     brokerenként külön MT5 telepítést szokás csinálni),
  2. a szervernév a MetaQuotes DNS-en feloldható regisztrált név (pl.
     `ICMarketsSC-Demo`), amit kézzel is meg lehet adni a terminálban,
  3. terminál GUI-ban kézzel hozzáadva.
- **Számlanyitás (demó vagy live) csak GUI-ból megy** — API-ból nincs rá hívás.
- Tehát a "melyik cég" válasza: **melyik termináltelepítésre mutat a `path`** +
  annak szerverlistája. Multi-brokerhez: brokerenként külön telepítési mappa
  (portable mode: `terminal64.exe /portable`), a plugin konfigjában path-onként.

**Headless fut, ha a terminál egyszer fut** (API-fedettség):

| Funkció | API hívás |
|---|---|
| Számlaállapot, equity, margin | `account_info()` |
| Pozíciók, nyitott/pending orderek | `positions_get()`, `orders_get()` |
| Orderek küldése/módosítása/zárása | `order_send()`, `order_check()` |
| Order/deal history (audit, recon) | `history_orders_get()`, `history_deals_get()` |
| Historikus bar/tick adat (ingest!) | `copy_rates_*()`, `copy_ticks_*()` |
| Szimbólumok elérése, specifikációk | `symbols_select()`, `symbol_info()` |
| DOM / market depth | `market_book_add()`, `market_book_get()` |
| Terminál állapot (fut-e, trade-tiltva-e) | `terminal_info()`, `version()` |

**Amihez terminál GUI kell (API nem éri el):**

- cég/broker keresése, **számlanyitás** (demó + live), jelszóváltás
- **Algo Trading bekapcsolása** (és a terminálban van egy *külön* opció is:
  "Disable automatic trading through the external Python API" — az is engedélyezve
  kell legyen!)
- kifizetés/transfer, chart-sablonok (mi szempontból irreleváns)

**Kritikus retcode-ok, amiket a bridge-nek kezelnie kell:**

- **10027** `TRADE_RETCODE_CLIENT_DISABLES_AT` — az Algo Trading ki van kapcsolva
  a terminálban → order_send sikertelen. Preflight: induláskor
  `terminal_info().trade_allowed` ellenőrzés, ha hamis → health event
  (`algo_trading: disabled`) a panelen badge-szel, nem próbálunk vakon tradolni.
- **10026** — szerveroldali tiltás (broker/számlatípus nem engedi).
- **10030** — "Unsupported filling mode": szimbólumonként lekérdezni a
  `SYMBOL_FILLING_MODE`-ot (FOK/IOC/RETURN) és a requestet ahhoz igazítani.
  Brokerfüggő, hardcode-olni nem szabad.
- 10018 market closed, 10019 no money, 10014 invalid volume (tick size/min lot).

**Bridge preflight checklist (induláskor, eredmény a `mt5.connection` topicra):**

1. `path` létezik + `initialize()` ok
2. login állapot, account_info elérhető
3. `trade_allowed` + az external-Python-API tiltó opció nincs bekapcsolva
4. szimbólumok selectálhatók, filling mode lekérdezve
5. server time → UTC offset meghatározása (DST-vel csúszik! pont ez a
   data_hub ingest és a bridge közös konverziós kódja)

Ebből következik a gyakorlati üzemmód: **a terminált egyszer kézzel beállítjuk**
(telepítés, szerver, számla, Algo Trading ON, majd minimalizálás), utána a
rendszer már headless él vele. A plugin konfigja: terminal path + login +
szerver, és jelszó **titkosítva tárolva** (vagy induláskori kézi bejelentkezés —
lásd döntési pontok).

### Fiókállapot UI — külön plugin, ami buszról él

A `MetaTrader5`-öt tartalmazó Python folyamat **headless marad**: csak I/O.
A fiókállapot-megjelenítés **külön `account_ui` plugin**, ami nem látja az
MT5-öt — csak a buszt figyeli, és `ui_render`-rel (ui_kit!) rajzol:

```
mt5_bridge_py ──► busz: account.snapshot, position.*, order.*, mt5.connection
                        │
account_ui (Python plugin) ◄── feliratkozás
    └── ui_render: UiNode fa a host egui paneljébe (ui_kit komponensek)
    └── ui.event fogadás (gombok) → gateway command topicra publish
```

**Miért külön plugin és nem a bridge-be építve:**

1. **Módfüggetlen:** a `backtest_core` **ugyanazokat a topicokat pubsubolja**
   (`account.snapshot`, `order.*`, `position.*`) a szimulált számláról.
   Tehát ugyanaz a fiókpanel működik backtestben ÉS live-ban — a panel nem tudja,
   melyik módban van, és nem is érdekli. Ez az 1:1 filozófia UI-oldali
   kiterjesztése: **a nézet az esemény-sémára él, nem a forrásra.**
2. **Életheadless bridge:** a bridge folyamat nem renderel, nem blokkolható
   UI-frissítéssel; a panel plugin összedőlhat/újraindítható a kereskedés
   függetlenül (process-izoláció).
3. **Fejleszthető külön:** MT5 hozzáférés nélkül is tesztelhető (backtest
   topicokkal vagy kézi publishal a Bus Inspectorból).

**Mit mutat a panel (javasolt UiNode-felépítés):**

- `badge` sor: kapcsolat állapota (`mt5.connection` → Connected / Reconnecting /
  Disconnected), broker, account, leverage
- `key_value` kártya: balance, equity, free margin, margin level, floating PnL
- `rich_table`: nyitott pozíciók (sor-action gombokkal: Close / Reverse)
- `rich_table` vagy `table`: pending orderek
- `log_view`: utolsó N order/fill/connection esemény
- Gombok (ui.event → `gateway.command` topic): **Kill-switch** (minden order
  visszavonása + pozíciók zárása), Pause/Resume, Reconnect

**Fontos gyakorlati korlátok:**

- **Throttle:** az `ui_render` teljes UiNode-fát küld per frissítés — 1 Hz-re
  vagy on-change-re kell throttle-ölni, sosem tick-szinten (JSON IPC költség).
  A nagyfrekvenciális adat maradjon a buszon, a panel csak snapshotot kér.
- **Egyirányú verziózás:** a topic payloadok (account/position/order) az SDK-ban
  definiált sémát kövessék, hogy panel és bridge egymástól függetlenül
  frissülhessen.
- A kill-switch a bridge-ben van implementálva (nem a panelben!) — a panel csak
  parancsot pubsubol; ha a panel elszáll, a kill-switch máshol is elérhető
  (Processes panel → bridge kill, és a bridge crashkor default action:
  pl. automatikus flatten vagy apenasítás, konfigurálható).

**Paritás-kockázatok, amiket tervezéskor kezelni kell:**

| Kockázat | Kezelés |
|---|---|
| Timezóna / server time | DB-ben UTC; bridge konvertál, ingest is konvertál — egy kód |
| Same-bar fill vs valóság | Next-bar-open default, dokumentált |
| Spread/slippage | Backtest tick fill modellel modellezhető |
| Reconnect / gap | Bridge kötegti a hiányzó barokat a DB-ből (data_hub út) |
| Partial fills, rejects | Order lifecycle mindkét oldalon ugyanaz (Filled/Rejected/Cancelled) |
| Determinizmus hiánya live-ban | Equity/trade event stream persistálva → replay/audit |

---

## 7. Stratégiakezelő és run-manager UI (`strategy_ui` plugin)

Ez a rendszer vezérlőpulója: itt látszanak a stratégiák, itt indítható
backtest és live. Ugyanaz a minta, mint a host `plugin_manager_ui` panelje:
registry snapshotok a buszon, command topicok felé.

**Két fogalom, amit élesen szét kell választani:**

- **Stratégia** = a kód (`sma_cross.py`) + konfig sémája. Statikus, a
  `strategies/` mappából scanneli (vagy a motor SDK-ja pubsubol
  `strategy.registry` snapshotot: név, config séma, checksum).
- **Run / Instance** = egy futás: stratégia + paraméterek + instrumentum +
  idősáv + mód (backtest / paper / live). Egy stratégiából bármennyi instance
  futhat párhuzamosan (pl. más-más szimbólum vagy paraméterkészlet).

**UI-felépítés (UiNode fák, ui_kit):**

1. **Stratégia lista** — `rich_table`: név, leírás, config mezők, checksum,
   utolsó futás; sor-action gombok: `Backtest…`, `Live…` (live csak akkor
   aktív, ha bridge connected).
2. **Új run form** — a bemeneti mezők a stratégia **config sémájából
   generálódnak automatikusan** (`select`/`text_input`/`slider` a típus szerint):
   - stratégia + paraméterek
   - instrumentum(ok), timeframe, dátumtartomány (backtest) — a
     data_hub katalógusból választható (mi érhető el)
   - fill modell, commissionek, induló tőke (backtest)
   - mód: backtest / **paper** / **live** (live = külön megerősítési lépcső,
     lásd lent)
3. **Runs tábla** — futó és lefutott backtestek: állapot, progress bar, gyors
   metrikák (CAGR, Sharpe, max DD), `Open result` gomb (equity/trade panel).
4. **Live instances tábla** — instance, stratégia, mód (paper/live), állapot
   (running/paused/stopped/error), PnL ma, sor-action: Pause / Resume / Stop /
   Close-all; a fiókpanelhez (account_ui) vezető link.

**Busz-felület (motor és UI között):**

| Topic | Irány | Tartalom |
|---|---|---|
| `strategy.registry` | motor → UI | elérhető stratégiák + config sémák snapshot |
| `run.request` | UI → motor | új backtest indítás (teljes spec) |
| `run.status` | motor → UI | futó runok állapota/progress snapshot |
| `run.result` | motor → UI | kész run összegzés (metrikák, runs/ path) |
| `strategy.command` | UI → motor/bridge | live instance start/pause/stop/close-all |
| `live.instance` | motor/bridge → UI | élő instance-ek állapota + PnL |

**Live indítás biztonsági lépcső (fontos!):**

- Live gomb **csak akkor aktív**, ha bridge connected + preflight OK.
- Kétlépcsős indítás: először **paper** ajánlott — a UI a live-t választáskor
  explicit megerősítést kér (confirm dialógus, kiírja: számla, lotméret,
  kill-switch elérhetősége).
- Live instance indításkor a motor **dry-run validációt** futtat: a stratégia
  `on_start`-ja lefut egy legutóbbi adatcsíkon (backfill), így a konfigurációs
  hibák (rossz szimbólum, hiányzó adat) nem élő orderben bukknak ki.
- Global kill-switch a fiókpanelen és itt is elérhető — parancs
  a `gateway.command` topicra, a bridge implementálja.

**Ki futtatja a stratégiákat live-ban:** a strategy host (PyO3) **több
instance-ot is tart egy folyamatban** (olcsó, egyszerű); a process-izoláció a
motor szinten marad. Hatalmas stratégia-load esetén később lehet instance-onként
külön folyamat, de alapértelmezetten nem.

---

## 7b. Repo-migráció (döntés rögzítve)

A rendszer **külön, privát repóba** kerül: `C:\Users\KESELYU\.t3\projects\kroner-trading\`
(a host-repó (`chart`) platformként marad, ahogy van — a SDK crate-ek ott élnek).

A repo létrejött és inicializálva: **https://github.com/Kroner-bit/kroner-trading.git**
(privát). Helyi klón: `C:\Users\KESELYU\.t3\projects\kroner-trading\`.
A README, .gitignore és ezen terv másolata (`plans/backtest_design.md`) már pusholva.
**A fejlesztés ebben a repóban, külön kontextusban folyik** — a host-repóban
csak a terv marad referenciaként.

Az első teendő az új kontextusban (a váz felállítása):

1. Új mappa + `git init` + `.gitignore` (`data/`, `runs/`, `target/`)
2. Új Cargo workspace: `crates/kroner_execution` váz
3. `kroner_plugin_api` + `kroner_ui_kit` **git-dependency** a host-repóra, pin-elve
   (fázis 1 elején a plugin API még mozgó célpont; stabilizálódáskor → crates.io)
4. Plugin-vázak (`backtest_core`, `data_hub`, `account_ui`, `strategy_ui`) +
   `sdk-python/kroner_strategy` + hello-stratégia
5. Build script, ami a kész DLL-eket/pyszkripteket a host `plugins/` mappájába
   másolja (`sync_plugins.ps1` minta)

A host-repó tartalma nem változik; a pluginek futásidőben kerülnek be hozzá.

---

## 8. Repo / workspace layout (javasolt)

```
├── crates/
│   └── kroner_execution/     # broker sim, portfolio, order types, metrics
│                              (backtest ÉS live később is ezt használja)
├── plugins/
│   ├── backtest_core/        # Rust plugin: event loop + PyO3 host + runs
│   ├── data_hub/             # ingest + DuckDB katalógus
│   ├── account_ui/           # fiókállapot panel (buszról él, backtest+live)
│   ├── strategy_ui/          # stratégia lista, run-manager, live instance-ek
│   ├── mt5_bridge_adapter/   # (fázis 3, Rust) IPC ↔ busz fordító
│   └── mt5_bridge_py/        # (fázis 3, Python) MetaTrader5 csatlakozó
├── sdk-python/
│   └── kroner_strategy/      # Strategy, Context, event typeok (PyPI majd)
├── strategies/
│   ├── sma_cross.py          # példák
│   └── ...
└── runs/                     # backtest eredmények (parquet + run manifest)
```

UI: a backtest eredményeket a Kroner egui panelekben mutatjuk (equity chart,
trade table, paraméter heatmap) — a chart-projekt nyilván erre is készül.

---

## 9. Fázisok

### Fázis 1 — MVP (backtest működjön)
1. `data_hub` + Parquet/DuckDB katalógus + CSV ingest + MT5 history download
2. `kroner_execution` crate: event típusok, broker sim (next-bar-open), portfolio
3. `backtest_core` plugin: event loop, PyO3 strategy host, basic metrics
4. `kroner_strategy` SDK + 1-2 példa stratégia
5. Run manifest + equity/trade export
6. `account_ui` panel plugin — már fázis 1-ben beépítjük, mert a
   `backtest_core` ugyanazokat a topicokat pubsubolja (account/position/order);
   live-nál automatikusan működik, új plugin nélkül
7. `strategy_ui` alap — stratégia lista, backtest indító form, runs tábla
   (nagyjából a plugin_manager_ui mintájára, ami már megvan)

### Fázis 2 — mélység
- Tick support, spread/slippage modellek, multi-symbol + multi-timeframe
- Optimizer (grid + walk-forward, worker processzek)
- Panel pluginek: equity chart, trade explorer, paraméter heatmap

### Fázis 3 — live (MT5)
- `mt5_bridge_py` (Python, MetaTrader5, headless) + `mt5_bridge_adapter`
  (Rust, IPC↔busz), paper/demo mode, élő feed → ugyanaz a `Strategy` kód
- Fiók UI: az `account_ui` plugin automatikusan működik (ugyanazok a topicok),
  jön a kill-switch gateway command és a connection-state topic (`mt5.connection`)
- `strategy_ui`: élő instance-tábla + live/paper indítás megerősítéssel,
  pause/stop/close-all parancsok
- State persistence, reconnect, order router hibakezelés
- Live monitoring panel (PnL, nyitott pozíciók, kill-switch)

---

## 10. Fő döntési pontok (megbeszélendő)

1. **PyO3 embed vs IPC-only** — javaslat: mindkettő, embed mint alapértelmezett.
2. **Tick adat kezdettől?** — javaslat: séma legyen ott, implementáció csak fázis 2.
3. **Broker API "broker-agnostic" réteg?** — MT5 csak az első live backend;
   ha később más broker (pl. REST) jön, a gateway port már kész rá.
4. **Adatforrás prioritize:** MT5 history (mert a live célnál ott tartunk) vs
   Binance/Dukascopy (olcsóbb/gyorsabb jut hozzá)? Javaslom: MT5 először.
5. **MT5 jelszó tárolása:** (a) Windows Credential Manager / DPAPI-ban titkosítva,
   full headless indulás, vs (b) csak terminálban mentve, API-ként csak a path
   és a login megadva, az első csatlakozás előtt kézi jelszó. Javaslom: (a) a
   felhasználó explicit engedélyével, default (b) — biztonsági szempontból
   a kisebb meglepetés.
6. **Több broker terminálkezelés:** plugin konfigban terminál-lista
   (path + login + szerver), az `mt5_bridge` instance-onként egy terminálhoz
   csatlakozik — így pár broker párhuzamosan kezelhető, de a katalógusban
   brokerenkénti symbol-map kell (EURUSD vs EURUSD.i stb.).
