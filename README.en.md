# Farm Helper

[中文](README.md) · English · [한국어](README.ko.md)

A Windows app that looks after farms in the Chinese browser game 托子的小警察农场. Paste the link of your farm, and it harvests, plants, waters, tends animals, delivers orders, fishes and mines, as far as you switch it on. It keeps going when you close its window: the icon is in the tray, at the right end of the taskbar.

**[Download the latest FarmHelper.exe](https://github.com/XuehangXu0907/farm-helper/releases/latest/download/FarmHelper.exe)** · [Release notes](https://github.com/XuehangXu0907/farm-helper/releases) · [Report a problem](https://github.com/XuehangXu0907/farm-helper/issues)

![Overview: how long each crop, animal and machine still takes, what the orders are missing, and what was earned today](docs/overview.en.png)

The farms and numbers in the picture are made up.

## Getting started

You need 64-bit Windows 10 or 11.

1. Download `FarmHelper.exe`. Any folder will do, and it can also stay in Downloads.
2. Double-click it. It has no paid signing certificate, so Windows may stop it: click **More info**, then **Run anyway**. If Smart App Control is on, there is no **Run anyway**, and you cannot use this app. A virus scanner may also take it for a trojan by mistake: it is not signed, and every new version is a file that nobody has seen before. All of its code is here, and GitHub builds the program straight from it. If you still have doubts, don't allow it.
3. Open your farm in a browser, copy the link from the address bar, paste it into the app and click **Save link**.

> **The farm link is the key to your farm.** Anyone who has it can play on your farm. Don't give it to others, and leave it out of problem reports.

At first only harvesting, planting, watering, fertilizing and stealing are on. If you don't want to steal, turn it off on the page **Neighbors**. The rest is under **All switches**: turn on what you want to use, or click **Turn all on**. That includes the switches that spend gold and the one that sends friend requests in your name. After turning all of them on or off, **Back to my choice** brings back what you had picked before.

## Language

The app speaks Chinese, English and Korean. It starts in the language of Windows, or in English if that is another one. You can change it on the page **Settings**.

The game itself is only in Chinese, so the app translates the names of crops, animals, fish and goods. Names of players stay as they are. New things in the game may show up in Chinese until the next version of the app, and the log files are always in Chinese.

## What it does

| Page | What it takes care of |
| --- | --- |
| Field | Harvest, plant, water, fertilize, buy fertilizer, open new plots, gather, clean up, catch bugs. You choose the crop, or let it pick the one that earns the most |
| Ranch | Collect, feed and pat, buy animals and feed, swap animals for better ones, breed, change and train pets |
| Workshop | Builds it, adds machines and keeps them busy: first what orders need, then what earns the most. That can be goods that another player asks for and pays well |
| Orders | Delivers as soon as everything is there, loads the ship (it stays only a few hours, so a crate of everything it pays well for is made ahead), swaps orders that lose money or cannot be done. For the guild orders that a whole server fills together, it delivers in one go once there is enough for a share of the reward |
| Trade | Sells what is left over, buys what orders are missing, sells to players who are looking for something, runs your stall |
| Fishing | Fishes, lands big fish, joins the fishing contests (at the lake from the shore, at sea on a boat, each with its own switch, only the first 30 casts, whose fish can be sold) |
| Mine & diving | Mines on the levels that pay most, smelts bars, upgrades the pickaxe, dives, upgrades the diving gear (what pays back soonest comes first), joins the daily treasure contest (goes home with the prize for taking part and does not compete for a place, then comes back in the last minute to dig at the big chest for a pirate coin), trades marks and pirate coins for treasure maps and digs where they lead (the coins go to the treasure mole first, which then comes along into the mine) |
| Rift Frenzy | Akali plays Bronze until the gold and the marks of the day are full. With **Win with every hero**, those that have not won yet take turns on Bronze until each has won once |
| Town | Does the errands of the day that pay more than their goods are worth: brings goods, takes messages, or walks through the town and picks things up. Talks to everybody in Demacia and Zaun and gives them something cheap that they like. Friends give fertilizer, treats and hero shards. Claims the daily basket of Zaun, and solves the mixture and the pipes of the day once the alchemy lab and the pumping station are built |
| Neighbors | Steals crops, helps with watering, makes friends, leaves poops at friends. You can tick people it must never steal from and set how many seconds it waits between two thefts |
| Rewards & upgrades | Check-in, tasks, achievements, mailbox, the daily wish at the town's fountain, museum, upgrades, heroes |
| Money | Where gold comes from and where it goes, down to every single entry |
| Game updates | Tells you what changed after an update of the game: numbers in the rules, new words and sentences on its page (in Chinese), and the announcements of its author |

- When it buys land, upgrades, animals or missing goods, it keeps at least 20,000 gold.
- Landing big fish, catching bugs, diving and Rift Frenzy only work on the real page of the game. For these it opens your farm in Edge in the background, without a window that you could see. A battle of Rift Frenzy takes about 15 minutes. Its picture is not drawn, so it needs hardly any processor time, and the farm goes on meanwhile.
- You can only steal from neighbors on the same server and from friends. With **Make friends** on, it accepts requests from others, and it also sends requests in your name to people on other servers who still play, once to each person.
- It leaves scratch cards, race bets, messages and letters alone. Those are up to you, on the page of the game.
- It can look after up to 6 farms at once. Click **+ Add farm** for another one.

It follows the current rules of the game. When they change, some things may stop working for a while, and the activity list says why. During an update the game is away for some minutes. The app waits and then goes on. Whether you use a tool like this is your own decision and your own risk: the people who make the game, and your neighbors, may not like it.

## Closing, quitting and starting with Windows

When you close or minimize the window, the app moves into the tray and the farms go on. To really stop it, right-click the icon in the tray and choose **Quit and stop the farms**.

To start it in the tray together with Windows, turn on **Start with Windows** on the page **Settings**. After you sign in, it runs without opening a window, and the farms go on with the switches you chose. If you move the program to another folder, open it there once, and it remembers the new place.

If you followed the earlier instructions and put a shortcut into the startup folder, there is nothing to do: the switch shows that it is on, and turning it off also deletes the shortcut.

## Automatic updates

They are on by default. The app looks for a new version one minute after its start and then every hour. It downloads the new version in the background, compares its checksum and checks that it runs. Then it switches when that does not disturb you:

- the window is in the tray, or you have not touched the computer for 5 minutes;
- no game or video fills the screen, and no fishing or treasure contest is on;
- every farm has finished what it was doing.

Afterwards the window is where it was, with the same settings and logs. If a new version does not start, the old one comes back by itself.

If you don't want to wait, click **Switch now** on the page **Settings**. You can also turn automatic updates off there. Then the app only looks when you click **Check for updates**.

## Your data

The app itself only talks to two places: the website of the game, and GitHub for updates. There are no statistics, and it collects nothing.

Settings and logs are in `%LOCALAPPDATA%\FarmHelper`. To see them, click **Open the folder** on the page **Settings**. Restarting the computer or updating the app does not touch them. If you delete them, you have to paste your link and choose your switches again.

Before 1.6.0, these files were next to the program. If it is in Downloads or on the desktop, they move by themselves after the update. If it has a folder of its own, they stay there.

| File | Content |
| --- | --- |
| `config.json`, `config-2.json` … | The **link** of each farm, its switches, and whom it asked to be friends |
| `farm-helper.log`, `farm-helper-2.log` … | What was done on each farm, with names of neighbors |
| `language.json`, `window.json`, `update.json` | The language, the size of the window, whether updates are automatic |
| `news.json` | The present rules and texts of the game, what its last updates changed, and its announcements |
| `farm-helper-browser` … in the folder for temporary files | The data of Edge in the background, which also has the link of your farm |

So don't pass these files on. To share the app, send the download link above. If you don't need the app any more, turn **Start with Windows** off, quit it from the tray, then delete the program, the folder above and those in the folder for temporary files. All it writes into the registry is the entry that starts it with Windows, and that goes away with the switch.

## Building it yourself

With the GNU toolchain of [Rust](https://rustup.rs), without Visual Studio:

```
rustup toolchain install 1.88.0-x86_64-pc-windows-gnu
cargo +1.88.0-x86_64-pc-windows-gnu test --release
cargo +1.88.0-x86_64-pc-windows-gnu build --release
```

The published program is built by GitHub with the toolchain of Microsoft (`-msvc`, which needs the build tools of Visual Studio), because it causes fewer false alarms. With the GNU toolchain, the program file only gets its name and version if `windres` is installed.

All texts are written in Chinese in the code and translated when they are shown. The translations are in [`src/lang`](src/lang), one line for each text: Chinese, English, Korean. If one of them is wrong, that line is all you have to change.

To publish a new version, change the version in `Cargo.toml`, commit it, and push a tag with the release notes. Its first line is the title, and the notes start after an empty line:

```
git tag -a v1.0.1
git push origin main v1.0.1
```

GitHub runs the tests, builds the app and publishes it. Computers with an older version get it within an hour.

[MIT License](LICENSE)
