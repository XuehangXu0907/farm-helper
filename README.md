# 农场助手

网页游戏「托子的小警察农场」的 Windows 挂机工具。粘贴你的农场链接，它就按你打开的开关收菜、播种、浇水、照看动物、交订单、钓鱼、下矿。关掉窗口它也继续跑，图标在任务栏右边的托盘里。

**[下载最新版 FarmHelper.exe](https://github.com/XuehangXu0907/farm-helper/releases/latest/download/FarmHelper.exe)** · [所有版本和更新说明](https://github.com/XuehangXu0907/farm-helper/releases) · [反馈问题](https://github.com/XuehangXu0907/farm-helper/issues) · [English](#english)

![总览：菜地、动物和机器各剩多少时间，订单还缺什么，今天赚了多少](docs/overview.png)

图里的农场和数字是编的。

## 开始用

需要 64 位的 Windows 10 或 11。

1. 下载 `FarmHelper.exe`，放进一个单独的文件夹。设置和日志会写在它旁边。
2. 双击打开。它没有花钱买签名证书，Windows 可能会拦一下：点「更多信息」，再点「仍要运行」。如果你开着「智能应用控制」，那里没有「仍要运行」，这个程序就用不了。
3. 在浏览器里打开你的农场，复制地址栏里的链接，粘贴到应用里，点「保存链接」。

> **农场链接就是你农场的钥匙。** 拿到它的人都能操作你的农场，所以别发给别人，反馈问题时也别贴出来。

第一次用，只开着收获、播种、浇水、施肥和偷菜。不想偷菜，就在「邻居」页关掉。其余的在「全部开关」里，想用哪个就打开哪个。

## 它能做什么

| 页面 | 会做的事 |
| --- | --- |
| 菜地 | 收获、播种、浇水、施肥、买肥料、开新地、采集、打扫、抓虫。种什么可以自己选，也可以让它挑最赚的 |
| 牧场 | 收、喂、摸，买动物和饲料，换更赚的动物，配种，换宠物和训练 |
| 加工坊 | 机器空着就做，先做订单要的，再做最赚的 |
| 订单 | 东西够了就交，装货船，换掉亏本或做不了的订单。全服一起凑的公会订单，凑够能领奖的份数才一次交齐 |
| 买卖 | 卖掉多余的，买订单缺的货，卖给求购的人，摆摊 |
| 钓鱼 | 钓鱼，溜大鱼，参加钓鱼大赛（只钓免费又能卖钱的那几竿） |
| 矿洞和潜水 | 挖矿、炼锭、升级镐子，潜水 |
| 邻居 | 偷菜，帮忙浇水，自动加好友，给好友拉屎。可以勾选永远不偷的人，也能设定两次之间隔几秒 |
| 奖励和升级 | 签到、任务、成就、信箱，捐博物馆，买升级，解锁英雄 |
| 收支 | 赚在哪里、花在哪里，每一笔都能查 |

- 开地、买升级、买动物和买缺的货时，金币至少留 20,000。
- 溜大鱼、抓虫和潜水要在真的网页上操作，它会在后台用 Edge 打开你的农场去做，你看不到窗口。
- 菜只能偷同服务器的邻居和好友的。打开「自动加好友」，它会同意别人的申请，也会用你的名字向别处还在玩的人发申请，每个人只问一次。
- 刮刮乐、赛跑下注、留言和写信它不碰，要你自己在网页上做。
- 最多能同时照看 6 个农场，点「+ 加农场」添加。

它是按游戏现在的规则写的。游戏改了规则，有的事可能暂时做不了，动态里会写明原因。用不用挂机工具由你自己决定，后果也由你自己承担：做游戏的人和你的邻居不一定喜欢。

## 关窗口、退出和开机启动

关掉或最小化窗口，它就收进托盘，农场照样跑。真的要停下来，右键点托盘图标，选「退出，农场不再自动跑」。

想让它开机就在托盘里跑：按 `Win + R`，输入 `shell:startup`，在打开的文件夹里给 `FarmHelper.exe` 建一个快捷方式，再打开快捷方式的属性，在「目标」最后加一个空格和 `--tray`。

## 自动更新

默认打开。启动 1 分钟后看一次，以后每小时看一次有没有新版。有就在后台下载，核对过校验值、也试过能不能运行以后，挑不打扰你的时候换上：

- 窗口收在托盘里，或者你 5 分钟没碰电脑；
- 没有全屏的游戏或视频，也不在钓鱼大赛里；
- 每个农场都做完了手上的事。

换好以后窗口还在原来的位置，设置和日志都不变。万一新版启动不了，它会自己换回旧版。

不想等，就在「设置」页点「现在换上」。不想要自动更新，在同一页关掉就行，之后只有你点「检查更新」时它才会去看。

## 你的数据

应用本身只和两个地方联系：游戏的网站，还有查更新用的 GitHub。没有统计，也不收集任何东西。

| 文件 | 内容 |
| --- | --- |
| `config.json`、`config-2.json` … | 每个农场的**链接**、开关，还有加过谁 |
| `farm-helper.log`、`farm-helper-2.log` … | 每个农场做过的事，里面有邻居的名字 |
| `window.json`、`update.json` | 窗口大小、是否自动更新 |
| 临时文件夹里的 `farm-helper-browser`… | 后台 Edge 的资料，里面也有你的农场链接 |

所以别把整个文件夹发给别人，要分享就发上面的下载地址。不用了，就先从托盘退出，再删掉这个文件夹、临时文件夹里的那几个，还有开机启动的快捷方式。它不写注册表。

## 自己编译

用 [Rust](https://rustup.rs) 的 GNU 工具链，不需要 Visual Studio：

```
rustup toolchain install 1.88.0-x86_64-pc-windows-gnu
cargo +1.88.0-x86_64-pc-windows-gnu test --release
cargo +1.88.0-x86_64-pc-windows-gnu build --release
```

发布新版：改 `Cargo.toml` 里的版本号并提交，再推一个写着更新说明的标签。标签的第一行是标题，空一行以后写说明：

```
git tag -a v1.0.1
git push origin main v1.0.1
```

GitHub 会跑测试、打包并发布，装着旧版的电脑在一小时内就会收到。

## English

Farm Helper is a Windows tray app that looks after farms in the Chinese web game 托子的小警察农场. Paste the link of your farm and turn on what it should do: harvest, plant, water, tend animals, deliver orders, fish, mine, trade and more. The app itself is only in Chinese.

- Download [FarmHelper.exe](https://github.com/XuehangXu0907/farm-helper/releases/latest/download/FarmHelper.exe) for 64-bit Windows 10 or 11 and put it into a folder of its own. It is not signed, so SmartScreen may ask: choose **More info**, then **Run anyway**.
- Anyone who has your farm link can play on your farm. Keep it private, also in bug reports.
- Updates install themselves when nobody is using the computer, after checking the SHA-256 value. If a new version does not start, the old one comes back. You can turn this off under 设置 (Settings).
- The app only talks to the website of the game and to GitHub.

[MIT License](LICENSE)
