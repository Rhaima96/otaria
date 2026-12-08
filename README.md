<p align="center"><img src="src/assets/mark.svg" width="96" alt="Otaria logo"></p>

<h1 align="center">Otaria for MariaDB</h1>

<p align="center">
A fast desktop client built only for MariaDB: system-versioned tables, binlog flashback, vectors, sequences, roles, Galera and more, surfaced instead of hidden.
</p>

<p align="center">
<a href="https://github.com/Rhaima96/otaria-releases/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/Rhaima96/otaria-releases?label=release"></a>
<img alt="macOS, Windows, Linux" src="https://img.shields.io/badge/platforms-macOS%20%C2%B7%20Windows%20%C2%B7%20Linux-blue">
<a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-green"></a>
</p>

<p align="center">
<b><a href="https://github.com/Rhaima96/otaria-releases/releases/latest">Download</a></b> ·
<b><a href="guide/README.md">User guide</a></b> ·
English, Français, Español, Italiano, Deutsch
</p>

![Time travel: a system-versioned table read "as of" a past date](guide/images/time-travel-as-of.png)

> **As seen on mariadb.org:** [Meet Otaria: the MariaDB client that stops treating MariaDB like MySQL](https://mariadb.org/meet-otaria-the-mariadb-client-that-stops-treating-mariadb-like-mysql/).
> Listed on the [MariaDB Ecosystem Hub](https://ecohub.mariadb.org/database-management/otaria), with the MariaDB Contributor badge.
> Two talks at **MariaDB Day Brussels**, 30 January 2027: Otaria, and MariaDB Vector.

## Why Otaria

Most SQL clients are built for many databases at once and show MariaDB as if it were MySQL, so its own features stay hidden. Otaria is made for MariaDB only: it detects the server and version, shows what it can do, and hides what it cannot. MySQL 5.7 to 8.4 works too, with the MariaDB-only screens hidden.

## MariaDB features, one click away

- **Time travel**: read a system-versioned table "as of" any moment, see every version of a row, compare two moments.
- **Undo a mistake from the binary log**: browse events by transaction, select the bad one, and Otaria writes the `mariadb-binlog --flashback` script in the editor for you to review and run. It never runs anything by itself.
- **Vectors**: vector columns and indexes, nearest-neighbour search from a tab or in plain SQL.
- **Safe schema changes**: the table designer tries `ALGORITHM=INSTANT` first, then online, and shows the progress of long `ALTER TABLE`s.
- **Sequences, application periods, ignored indexes, JSON editor, `JSON_TABLE`**.
- **Galera and replication**: cluster state, nodes and flow control, replication channels, refreshed live.

| Binary log, by transaction | Row history |
|---|---|
| ![Binlog events grouped by transaction, with Undo selection](guide/images/binlog-by-transaction.png) | ![Every version of a row in a system-versioned table](guide/images/row-history.png) |
| **Vector search** | **Galera cluster** |
| ![Nearest neighbours of a product](guide/images/vector-nearest-neighbours.png) | ![Three-node Galera cluster with flow control](guide/images/galera-cluster.png) |

## The everyday side

- **Connections**: TLS (with CA and client certificates) and SSH tunnels (keys and certificates). Passwords live in the system keychain, never in a file.
- **SQL editor**: autocomplete, several result sets, `DELIMITER` for routine bodies, `ANALYZE` plans, history and favourites. Destructive statements ask first.
- **Data grid**: edit cells, add and delete rows; every change is shown as SQL and run in one transaction. Tables without a primary key are read-only.
- **Find anything** with `Mod+P`: tables, columns, routine bodies.
- **Import and export** SQL and CSV, **compare** two databases (even on different servers) and get a migration script, **ER diagram** as SVG, PNG or Mermaid.
- **Server administration**: users and roles, processes, status, variables, engines, plugins.
- **Space and index health**: table sizes, duplicate and covered indexes, indexes never used (MariaDB `userstat`), with a safe "ignore first, drop later" path.
- **Diagnostics**: slow query log, the latest deadlock explained transaction by transaction, scheduled events and the scheduler state.

![ER diagram of a database](guide/images/er-diagram.png)

## Install

Download the installer for your system from [otaria-releases](https://github.com/Rhaima96/otaria-releases/releases/latest): `.dmg` for macOS (signed and notarized, Apple Silicon and Intel), `.exe` or `.msi` for Windows, `.deb`, `.rpm` or `.AppImage` for Linux. The app updates itself. Details in the [installation guide](guide/installation.md).

> Status: early development (0.1.x). Feedback and ideas are welcome in [issues](https://github.com/Rhaima96/otaria/issues).

## Develop

Requirements: Node 20+, Rust (stable), and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS.

```bash
npm install
npm run tauri dev      # run the app
npm run build          # i18n check + type check + frontend build
cd src-tauri && cargo test
```

Stack: Tauri 2 (Rust) · Vue 3 + TypeScript · Tailwind CSS v4 · shadcn-vue · vue-i18n.

## License

[MIT](LICENSE).

MariaDB is a registered trademark of MariaDB Foundation / MariaDB plc. Otaria is an independent project, not affiliated with or endorsed by them.
