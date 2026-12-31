// Plays 峡谷狂潮 on the farm page: opens it, walks with the mouse and chooses cards with the keys, like a player. The page moves
// the battle on, counts everything and tells the game about it. The numbers in here come from many thousand battles against the
// page's own code. Without a page this only gives the two parts that decide something, so that they can be tried out.
(() => {
    // ---------------------------------------------------------------- Walking

    const WALK = {
        delay: 0, // Sixtieths of a second until a step is taken. The page turns the hero at once
        near: 190, // Foes further away do not matter yet
        foes: 36, // The nearest ones that are looked at
        dt: 0.12, first: 4, then: 8, // Seconds of one step ahead, and the steps before and after a turn
        ways: 16, turns: 5, keep: 4, // Directions, turns that follow each, and how many of the best get them
        gap: 12, close: 1, fade: 0.93, // How much the nearness of a foe costs, and how much less it counts with each step ahead
        mid: 0.02, wide: 45, // The same for the crowd at the end of the way
        loot: 3, low: 0.35, // What lies around is worth less with little life left
        prey: 30, seek: 110, // What it is worth to get as near as this to a boss. Otherwise some heroes gather gems out of its reach for ever
        far: 150, side: 15, // How fast that falls with the distance along the way, and beside it
        hunt: 0.1, range: 60, // Foes just out of reach are good to have
        smoke: 35, shield: 0.4, inertia: 0.15,
        stay: 1, calm: 0.5, // How much more counts what lies straight on, and the cost up to which there is no danger
        ahead: 0.7, // How much a blow on the ground counts that comes later, when the best directions are picked
        hurry: 0.5, soon: 0.3, clear: 2, // How much it costs to be still in its circle, the more the sooner it comes, and the room to keep from it
        boss: 0, room: 75, // Bosses hit everything around them, so being nearer than that costs more
        fear: 3, // How much more a hit costs that takes most of the life that is left
        block: 0.25, // The same for the spell shield. It takes any hit, so it is not for one that could be dodged
    };
    const MOST = 64;
    const row = () => new Float64Array(MOST);
    // The foes: where they are, their size with that of the player, speed, damage, how long they stand still, weight and their rush
    const [X, Y, SIZE, SPEED, HIT, STILL, WEIGHT, RUSH_X, RUSH_Y, RUSH_AT, RUSH_FOR] = Array.from({ length: 11 }, row);
    // Where they are while a way is tried out, and at its turn
    const [AX, AY, TX, TY] = Array.from({ length: 4 }, row);
    const WAYS = Array.from({ length: WALK.ways }, (_, i) => [Math.cos(i * 2 * Math.PI / WALK.ways), Math.sin(i * 2 * Math.PI / WALK.ways)]);

    // The direction that loses the least life within the next seconds and brings the most. Foes walk straight at the player, so
    // their way can be told in advance.
    function walk(w, moving) {
        const P = w.P, o = WALK, late = o.delay / 60, dt = o.dt;
        const speed = w.hero.spd * w.st.spd * (P.haste > 0 ? P.hasteK : 1) * (P.hide ? 1.25 : 1);
        const px = P.x + moving[0] * speed * late, py = P.y + moving[1] * speed * late;
        const life = P.hp / P.max, guard = P.guard > 0.3 ? 0.7 : 1;
        const hurt = damage => Math.max(1, damage - w.st.armor) * guard;

        // The nearest foes, moved on to the moment when the answer counts
        const near = [];
        for (const f of w.foes) {
            if (f.dead || !f.dmg) continue;
            const dx = f.x - px, dy = f.y - py, reach = f.boss ? 300 : o.near;
            if (Math.abs(dx) <= reach && Math.abs(dy) <= reach) near.push([Math.sqrt(dx * dx + dy * dy) - f.r - (f.boss ? 80 : 0), f]);
        }
        if (near.length > o.foes) {
            near.sort((a, b) => a[0] - b[0]);
            near.length = o.foes;
        }
        const n = near.length;
        for (let i = 0; i < n; i += 1) {
            const f = near[i][1], act = f.act;
            X[i] = f.x; Y[i] = f.y; SIZE[i] = f.r + P.r;
            SPEED[i] = act && act.k !== 'rush' ? 0 : f.spd * (f.slowT > 0 ? 1 - f.slow : 1);
            HIT[i] = hurt(f.dmg); STILL[i] = Math.max(0, f.stun); WEIGHT[i] = f.boss ? 6 : f.elite ? 3 : 1;
            RUSH_AT[i] = 1e9; RUSH_FOR[i] = 0;
            if (act?.k === 'rush') {
                RUSH_X[i] = act.on ? act.vx : Math.cos(act.ang) * 235; RUSH_Y[i] = act.on ? act.vy : Math.sin(act.ang) * 235;
                RUSH_AT[i] = act.on ? 0 : act.t; RUSH_FOR[i] = act.on ? act.t : 0.85;
            }
            if (STILL[i] < late) {
                const dx = px - X[i], dy = py - Y[i], d = Math.sqrt(dx * dx + dy * dy) || 1, go = Math.min(d, SPEED[i] * late);
                X[i] += dx / d * go; Y[i] += dy / d * go;
            }
            STILL[i] = Math.max(0, STILL[i] - late);
        }
        const around = (thing, reach) => Math.abs(thing.x - px) < reach && Math.abs(thing.y - py) < reach;
        const shots = w.bad.filter(b => around(b, 260)).map(b => [b.x + b.vx * late, b.y + b.vy * late, b.vx, b.vy, b.r + P.r, hurt(b.dmg)]);
        const spots = w.haz.filter(z => around(z, 260)).map(z => [z.x, z.y, z.r + P.r * 0.4, z.delay - z.t - late, z.delay + z.dur - z.t - late, hurt(z.dmg)]);
        // Neither foes nor shots reach the player in smoke
        const smoke = w.zones.filter(z => z.k === 'smoke' && !z.done).map(z => [z.x, z.y, (z.r - 3) ** 2, z.delay + z.dur - z.t - late]);
        const hidden = (x, y, t) => smoke.some(z => t < z[3] && (x - z[0]) ** 2 + (y - z[1]) ** 2 < z[2]);
        const safeFor = Math.max(P.inv, P.hurtT, P.dash ? P.dash.t : 0, w.freeze) - late, frozenFor = w.freeze - late;

        let x = 0, y = 0, safe = 0, sure = 0, blocks = 0, shield = 0;
        const start = () => {
            x = px; y = py; safe = sure = safeFor; blocks = P.block; shield = P.shT > 0.3 ? P.sh : 0;
            for (let i = 0; i < n; i += 1) { AX[i] = X[i]; AY[i] = Y[i]; }
        };
        let cost = 0;
        const hit = (damage, t, fade) => {
            if (blocks > 0) { blocks -= 1; cost += damage * o.block * fade; safe = t + 0.7; return; }
            const held = Math.min(shield, damage), left = damage - held * (1 - o.shield);
            shield -= held; cost += left * (1 + o.fear * Math.min(1, left / P.hp)) * fade; safe = t + 0.42;
        };
        // Goes one stretch. Returns what it costs, and leaves everybody where they are afterwards.
        const go = (dx, dy, from, steps) => {
            cost = 0;
            for (let k = from + 1; k <= from + steps; k += 1) {
                const t = k * dt, fade = o.fade ** k, frozen = t < frozenFor;
                x += dx * speed * dt; y += dy * speed * dt;
                let worst = 0, close = 0, burn = 0;
                for (let i = 0; i < n; i += 1) {
                    if (t > RUSH_AT[i] && t - RUSH_AT[i] < RUSH_FOR[i] + dt) { AX[i] += RUSH_X[i] * dt; AY[i] += RUSH_Y[i] * dt; }
                    if (frozen) continue;
                    const ax = x - AX[i], ay = y - AY[i], d = Math.sqrt(ax * ax + ay * ay) || 0.01, walks = t > STILL[i] && t < RUSH_AT[i];
                    if (walks) { const share = SPEED[i] * dt < d ? SPEED[i] * dt / d : 1; AX[i] += ax * share; AY[i] += ay * share; }
                    const gap = d - (walks ? SPEED[i] * dt * 0.5 : 0) - SIZE[i];
                    if (gap < 0) {
                        if (t > STILL[i] && HIT[i] > worst) worst = HIT[i];
                        close += HIT[i];
                    } else if (gap < 50) close += HIT[i] * Math.exp(-gap / o.gap);
                    if (WEIGHT[i] === 6 && gap < o.room) close += HIT[i] * o.boss * (1 - gap / o.room);
                }
                if (smoke.length && hidden(x, y, t)) worst = close = 0;
                else for (const s of shots) {
                    // Where it comes nearest within this stretch. A fast one would be past the hero at its end.
                    const sx = s[0] + s[2] * t - x, sy = s[1] + s[3] * t - y + 6, vx = s[2] - dx * speed, vy = s[3] - dy * speed;
                    const ago = Math.max(0, Math.min(dt, (sx * vx + sy * vy) / (vx * vx + vy * vy || 1)));
                    const gap = Math.hypot(sx - vx * ago, sy - vy * ago) - s[4];
                    if (gap < 0) worst = Math.max(worst, s[5]); else if (gap < 20) close += s[5] * Math.exp(-gap / 5);
                }
                // The ground, exactly at the moments when it burns. It is better to be out of there early, because something can
                // come in the way later.
                for (const z of spots) {
                    if (t <= z[3]) {
                        if (z[3] - t < 1 && Math.hypot(z[0] - x, (z[1] - y) * 1.15) < z[2] + o.clear) close += z[5] * o.hurry * Math.exp((t - z[3]) / o.soon);
                        continue;
                    }
                    if (t - dt >= z[4] + 0.03) continue;
                    let gap = 1e9;
                    for (const ago of [t - Math.max(z[3], t - dt), Math.max(0, t - Math.max(z[4], z[3]))]) gap = Math.min(gap, Math.hypot(z[0] - x + dx * speed * ago, (z[1] - y + dy * speed * ago) * 1.15) - z[2]);
                    if (gap < o.clear) burn = Math.max(burn, z[5]); else if (gap < 14) close += z[5] * Math.exp(-gap / 4);
                }
                // Nothing hurts for a moment after a hit. That a foe will hit her just before the ground does is nothing to rely on.
                if (burn > 0 && t > sure) { hit(burn, t, fade); sure = t + 0.42; }
                if (worst > 0 && t > safe) hit(worst, t, fade);
                cost += close * o.close * fade * dt;
            }
            return cost;
        };

        // What lies around, and what each is worth. The awakened requiem gathers all the experience by itself.
        const swept = w.skills.some(s => s.id === 'karthus_r' && s.evo);
        const things = [];
        const thing = (g, worth, reach) => things.push([g.x - px, g.y - py, worth, reach]);
        for (const g of w.gems) if (!g.got && (g.gold || !swept) && around(g, 280)) thing(g, g.gold ? 5 : Math.min(3, 0.5 + (g.n || 1) * 0.25), 34 * (w.st.pick || 1));
        const drops = { chest: 26, honey: life < 0.7 ? 34 : 2, purse: 16, zhonya: life < 0.6 ? 18 : 6, drake: 10, scry: 9, blast: 8, dagger: 4 };
        for (const d of w.drops) if (!d.done) thing(d, drops[d.k] ?? 1, 10);
        for (const v of w.wards) thing(v, 7, 10);
        for (const f of w.foes) if (f.boss && !f.dead && Math.hypot(f.x - px, f.y - py) > o.seek) thing(f, o.prey, o.seek);

        // Every direction for half a second first, then the best ones with a turn for another second
        const brave = o.loot * (o.low + (1 - o.low) * life), tried = [];
        for (let c = -1; c < WAYS.length; c += 1) {
            const [dx, dy] = c < 0 ? [0, 0] : WAYS[c];
            start();
            const cost = go(dx, dy, 0, o.first);
            let gain = 0;
            // What lies on this way counts, the more the sooner it comes. Leaving other things behind costs nothing. If it did, the
            // hero would stand still in the middle of them.
            for (const [gx, gy, worth, reach] of things) {
                const along = gx * dx + gy * dy;
                if (along > 0) gain += worth * Math.exp(Math.min(0, reach - along) / o.far + Math.min(0, reach - Math.abs(gx * dy - gy * dx)) / o.side);
            }
            // Without danger, what lies on the way that it goes already counts more. Or it cannot decide among many things.
            const same = moving[0] * dx + moving[1] * dy;
            let value = brave * gain * (cost < o.calm ? 1 + o.stay * same : 1) + same * o.inertia;
            if (smoke.length && hidden(x, y, o.first * dt + 0.3)) value += o.smoke;
            for (let i = 0; i < n; i += 1) {
                const gap = Math.sqrt((x - AX[i]) ** 2 + (y - AY[i]) ** 2) - SIZE[i];
                if (gap < o.range && gap > 4) value += o.hunt * WEIGHT[i];
            }
            // A blow on the ground that comes after this stretch: is the hero out of it by then if it just goes on?
            let blow = 0;
            for (const z of spots) if (z[3] > o.first * dt && z[3] < (o.first + o.then) * dt) {
                if (Math.hypot(z[0] - px - dx * speed * z[3], (z[1] - py - dy * speed * z[3]) * 1.15) < z[2] + 2) blow = Math.max(blow, z[5]);
            }
            tried.push([value - cost - blow * o.ahead * (1 + o.fear * Math.min(1, blow / P.hp)), c, dx, dy, value]);
        }
        tried.sort((a, b) => b[0] - a[0]);
        let best = null;
        for (const [, c, dx, dy, value] of tried.slice(0, o.keep)) {
            start();
            const cost = go(dx, dy, 0, o.first), turn = [x, y, safe, sure, blocks, shield];
            for (let i = 0; i < n; i += 1) { TX[i] = AX[i]; TY[i] = AY[i]; }
            let least = 1e18;
            for (let k = 0; k < o.turns; k += 1) {
                const at = c < 0 ? Math.round(k * WAYS.length / o.turns) : c + Math.round((k - (o.turns - 1) / 2) * WAYS.length / 8) + WAYS.length;
                const next = WAYS[at % WAYS.length];
                [x, y, safe, sure, blocks, shield] = turn;
                for (let i = 0; i < n; i += 1) { AX[i] = TX[i]; AY[i] = TY[i]; }
                let more = go(next[0], next[1], o.first, o.then);
                for (let i = 0; i < n; i += 1) more += o.mid * HIT[i] * Math.exp((SIZE[i] - Math.sqrt((x - AX[i]) ** 2 + (y - AY[i]) ** 2)) / o.wide);
                least = Math.min(least, more);
            }
            const score = value - cost - least;
            if (!best || score > best[0]) best = [score, dx, dy];
        }
        return [best[1], best[2]];
    }

    // ---------------------------------------------------------------- Choosing

    // The gear, or the other skill, that awakens each skill once that is at its last level
    const PARTNERS = {
        edge: 'garen_q darius_e amumu_e orianna_q', heart: 'garen_w annie_r akali_w amumu_q ekko_r',
        cap: 'garen_e darius_r lux_r veigar_q akali_r orianna_r jinx_r', crit: 'garen_r darius_w yasuo_q zed_r katarina_e leesin_r masteryi_e',
        blood: 'darius_q yasuo_r zed_e katarina_r leesin_w diana_e draven_w', ionian: 'yasuo_w katarina_q ziggs_w masteryi_r',
        boots: 'yasuo_e zed_w akali_q katarina_w leesin_q ahri_r', staff: 'lux_q annie_w veigar_e orianna_w diana_r draven_q',
        seal: 'lux_w veigar_r diana_q jinx_e singed_q', torment: 'lux_e annie_q rumble_r ziggs_e', sun: 'annie_e leesin_e',
        hurricane: 'veigar_w zed_q akali_e rumble_e ahri_w kennen_r', spirit: 'amumu_w rumble_w masteryi_w', roa: 'amumu_r diana_w ekko_q ashe_r',
        rfc: 'rumble_q sivir_q jinx_q', mejai: 'ahri_q ziggs_r karthus_r sona_q', gloves: 'ahri_e ziggs_q draven_e sivir_w',
        angel: 'orianna_e ekko_w sivir_e lucian_r', trinity: 'masteryi_q ekko_e sivir_r', collector: 'draven_r jinx_w yuumi_q',
        xayah_q: 'rakan_q', rakan_q: 'xayah_q',
    };
    const PARTNER = Object.fromEntries(Object.entries(PARTNERS).flatMap(([partner, skills]) => skills.split(' ').map(skill => [skill, partner])));
    const heroOf = skill => skill.split('_')[0];

    // What a card is worth: levels of skills the hero has, new ones, and gear. How much each skill of another hero and each gear does for
    // a hero's life was measured in hundreds of battles that had them in random order. What hits often protects best.
    const CARDS = {
        own: 10, level: 0.6, newOwn: 11, newGuest: 10, few: 2, big: 3, pair: 5, gear: 1, unknown: 4, reroll: 12, ban: 14,
        skills: {
            akali_w: 12, akali_q: 4, masteryi_e: 4, draven_w: 3.8, leesin_q: 3.8, annie_e: 3.8, rumble_e: 3.8, jinx_q: 3.5, lux_q: 3.4,
            yasuo_q: 3.2, amumu_q: 3.1, garen_q: 3, ekko_q: 2.8, orianna_e: 2.7, ahri_q: 2.7, darius_q: 2.6, ashe_r: 2.3, sivir_e: 1.7,
            lucian_r: 1.7, rumble_w: 1.7, diana_w: 1.6, ahri_e: 1.6, diana_q: 1.5, garen_w: 1.4, leesin_w: 1.3, katarina_q: 1.2,
            kennen_r: 1.2, zed_q: 1.2, katarina_w: 1.2, amumu_w: 1.1, leesin_e: 0.9, veigar_e: 0.9, annie_q: 0.9, orianna_q: 0.9,
            darius_w: 0.8, diana_e: 0.7, karthus_r: -0.5, darius_e: -0.7, sona_q: -0.8, masteryi_w: -0.9, yuumi_q: -0.9, akali_e: -0.9,
            ahri_w: -1, draven_e: -1, singed_q: -1.1, lux_e: -1.1, ziggs_q: -1.5, ziggs_e: -1.5, annie_w: -1.9, veigar_w: -2.1,
            masteryi_q: -2.2, katarina_e: -2.3, rakan_q: -2.5, yasuo_w: -2.6, xayah_q: -3.1,
        },
        items: {
            angel: 15, mage: 15, heart: 15, hurricane: 13, blood: 12, ionian: 11, siphon: 11, evil: 11, spirit: 10, staff: 10, typhoon: 9,
            swift: 9, trinity: 9, erode: 9, jewel: 9, stand: 8, edge: 8, roa: 8, crit: 8, thirst: 8, inferno: 8, brain: 7, goliath: 7,
            slayer: 7, tank: 7, cap: 7, vuln: 6, seal: 6, boots: 6, glass: 6, shrink: 5, escape: 5, gloves: 5, sun: 5, torment: 5, rfc: 4,
            mejai: 1, collector: 1,
        },
        runes: ['conq', 'harvest', 'tempo', 'electro', 'grasp', 'comet', 'fleet', 'aery', 'first', 'pta', 'glacial', 'phase', 'after', 'book'],
    };

    // Which card to take, or which button to press instead, and for which card
    function choose(w, cards) {
        const o = CARDS, own = new Set(w.skills.map(s => s.id)), worn = new Set(w.gear.map(gear => gear.id)), wanted = new Map();
        for (const s of w.skills) if (!s.evo) {
            const most = s.id.endsWith('_r') && heroOf(s.id) === w.hero.id ? 3 : 5;
            wanted.set(PARTNER[s.id], Math.max(wanted.get(PARTNER[s.id]) || 0, s.lv / most));
        }
        const dealt = Object.values(w.hits).reduce((sum, hit) => sum + hit, 1);
        const worth = card => {
            if (card.k === 'skill') {
                const extra = o.skills[card.id] ?? (card.id.endsWith('_r') && heroOf(card.id) === w.hero.id ? o.big : 0);
                if (own.has(card.id)) return extra + o.own + o.level * card.lv;
                return extra + (heroOf(card.id) === w.hero.id ? o.newOwn : o.newGuest) + (w.skills.length < 4 ? o.few : 0);
            }
            if (card.k === 'gear') {
                const share = card.lv > 1 ? 0 : wanted.get(card.id) || 0;
                return (o.items[card.id] ?? o.unknown) + o.gear + (share ? o.pair * (0.4 + 0.6 * share) : 0);
            }
            if (card.k === 'limit') return 5 + 4 * (w.hits[card.id] || 0) / dealt;
            return card.k === 'honey' && w.P.hp < w.P.max / 2 ? 12 : card.k === 'honey' ? 2 : 4;
        };
        // Nothing new has a place once all six are taken
        const fits = card => card.k === 'skill' ? own.has(card.id) || own.size < 6 : card.k !== 'gear' || worn.has(card.id) || worn.size < 6;
        const values = cards.map(card => worth(card) - (fits(card) ? 0 : 100)), best = Math.max(...values);
        if (best < o.reroll && w.rolls > 0) return ['刷新'];
        if (best < 0 && w.skips > 0) return ['跳过'];
        // A card that is left out makes room for another one at once and does not come back. Only skills and gear can be left out.
        const least = cards.map((card, i) => ['skill', 'gear'].includes(card.k) ? values[i] : Infinity), worst = Math.min(...least);
        if (best < o.ban && w.bans > 0 && worst < Infinity) return ['排除', least.indexOf(worst)];
        return [null, values.indexOf(best)];
    }

    function chooseRune(runes) {
        const place = runes.map(rune => (CARDS.runes.indexOf(rune) + 99) % 99); // Unknown ones come last
        return place.indexOf(Math.min(...place));
    }

    // What the page lists at the end of a battle: a picture, which is an empty span at first, then the number and the name. The game
    // counts gold and marks itself.
    function spoils(result) {
        const things = [...result.querySelectorAll('.wd-got li')].map(thing => ['span:last-child', 'b'].map(part => thing.querySelector(part)?.textContent));
        return things.filter(([name, count]) => count && !['金币', '峡谷徽记'].includes(name)).map(([name, count]) => `${name} ×${count.slice(1)}`);
    }

    if (typeof document === 'undefined') return { walk, choose, chooseRune, spoils };

    // ---------------------------------------------------------------- The page

    const words = button => button.getAttribute('aria-label') || button.textContent;
    const find = (where, text) => [...document.querySelectorAll(where)].find(button => words(button).includes(text));
    const press = key => window.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
    const farm = () => {
        const stage = document.querySelector('.fg-stage'), key = stage && Object.keys(stage).find(k => k.startsWith('__reactFiber$'));
        for (let part = key && stage[key]; part; part = part.return)
            for (let hook = part.memoizedState; hook && typeof hook === 'object' && 'next' in hook; hook = hook.next)
                if (typeof hook.memoizedState?.current?.worldToScreen === 'function') return hook.memoizedState.current;
    };
    // Nothing is clicked again before the page has had time to answer
    let rest = 0;
    const once = (pause, act) => {
        if (performance.now() < rest) return;
        rest = performance.now() + pause;
        act();
    };

    const me = { step: 'lobby', error: null, time: 0, level: 0, kills: 0, won: false, loot: [] };
    let order = null, home = null, scene = null, starts = 0, stopping = false, way = [0, 0], pressed = false, window_ = null, since = 0;

    const lobby = () => {
        home ??= farm();
        const now = home?.wild?.();
        if (now?.w) return begin(now);
        const refused = document.querySelector('.fg-toast.is-bad')?.textContent;
        if (starts > 0 && refused || starts > 3) { me.error = refused || '点了开始，没有开局'; return; }
        if (!document.querySelector('.wd-camp')) return once(900, () => find('button', '狂潮')?.click());
        const hero = [...document.querySelectorAll('.wd-roster button')].find(button => words(button) === order.hero);
        const level = find('.wd-diff button', order.level), start = document.querySelector('.wd-start');
        if (!hero || !level || !start) return;
        if (level.disabled) { me.error = '这个难度还没解锁'; return; }
        const chosen = button => button.getAttribute('aria-checked') === 'true';
        if (!chosen(hero)) return once(700, () => hero.click());
        if (!chosen(level)) return once(700, () => level.click());
        if (!start.disabled) once(5000, () => { starts += 1; start.click(); });
    };

    // Nobody looks at this page. The battle goes on in real time by the page's own code, only the picture is left out.
    const begin = now => {
        scene = now;
        me.step = 'battle';
        const { game } = scene, loop = game.loop, tell = scene.tell.bind(scene);
        let told = 0;
        scene.draw = () => { scene.fxs.length = 0; scene.nums.length = 0; };
        scene.tell = at_once => { if (at_once || performance.now() - told > 2000) { told = performance.now(); tell(at_once); } };
        loop.callback = (...time) => { lead(); game.headlessStep(...time); };
        loop.forceSetTimeOut = true;
        loop._target = 50;
        loop.sleep();
        loop.wake();
        const still = document.createElement('style');
        still.textContent = '*,*::before,*::after{animation:none!important;transition:none!important}';
        document.head.append(still);
    };

    // The page walks towards the pressed mouse, and stands still while that is on the hero. It forgets the button at every window.
    const lead = () => {
        const { w } = scene;
        if (scene.asked || scene.hold || scene.done || w.over) return;
        way = walk(w, way);
        const { width, zoom } = scene.cameras.main, { canvas } = scene.game, box = canvas.getBoundingClientRect(), scale = scene.scale.displayScale;
        const mouse = kind => canvas.dispatchEvent(new MouseEvent(kind, {
            bubbles: true, cancelable: true, button: 0, buttons: kind === 'mouseup' ? 0 : 1,
            clientX: box.left + (width / 2 + way[0] * 90 * zoom) / scale.x, clientY: box.top + (scene.midY + way[1] * 90 * zoom) / scale.y,
        }));
        if (pressed && !scene.mouse) mouse('mouseup');
        mouse(pressed && scene.mouse ? 'mousemove' : 'mousedown');
        pressed = true;
    };

    const battle = () => {
        const { w } = scene;
        Object.assign(me, { time: w.t, level: w.lv, kills: w.kills, won: w.won });
        const result = document.querySelector('.wd-result');
        if (result) {
            const again = find('.wd-result button', '重新领取');
            if (again) once(4000, () => again.click()); // The line was down
            else if (!result.querySelector('.is-wait')) {
                me.loot = spoils(result);
                me.step = 'over';
            }
            return;
        }
        if (find('.wd-pause button', '继续挑战')) return once(800, () => find('.wd-pause button', '结算').click()); // The battle is won
        if (scene.asked !== window_) [window_, since] = [scene.asked, performance.now()];
        if (scene.asked) {
            // The page takes no answer in the first moment
            if (performance.now() - since < 600) return;
            since = performance.now();
            if (scene.asked === 'cards') {
                const [button, card] = choose(w, w.offer());
                const waits = find('.wd-acts button', '取消'); // For the card that is to be left out
                if (waits ? button !== '排除' : button) (waits || find('.wd-acts button', button)).click(); else press(String(card + 1));
            } else press(scene.asked === 'rune' ? String(chooseRune(w.runeAsk) + 1) : 'Enter');
            return;
        }
        if (!stopping || w.over) return;
        const end = find('.wd-pause button', '结束');
        once(600, () => end ? end.click() : press('Escape')); // It asks once more, on the same button
    };

    const timer = setInterval(() => {
        try {
            if (order && !me.error && me.step !== 'over') (scene ? battle : lobby)();
        } catch (error) {
            me.error = String(error);
        }
    }, 100);
    window.farmBattle = {
        begin: (hero, level) => { order ??= { hero, level }; },
        stop: () => { stopping = true; },
        tell: () => ({ ...me }),
    };
})()
