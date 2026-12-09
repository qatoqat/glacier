package {
import flash.display.Sprite;
import flash.events.Event;
import flash.events.TimerEvent;
import flash.external.ExternalInterface;
import flash.utils.Timer;

/**
 * The game's bar beside it, one column each side, where the window is wider than the game
 * (phones held sideways): a glacier module, loaded over the game while the setting is on.
 * It moves the client's AVM1 dock through glacier's `glacier_avm1` bridge (see
 * ruffle_core::avm1_bridge): its buttons, their icons, the bar's panel stood upright behind
 * each column, the chat box only while chatting, and a larger chat log drawer.
 * glacier calls `glacier_pointer_up(x, y)` before a tap's release reaches the game and
 * `glacier_pointer_done()` after, `glacier_back()` for the Back button (true: it closed the chat
 * box) and `glacier_unload_side_bar()` before it takes the module away.
 */
public class SideBar extends Sprite {
    // The layout: change, build (modules/build.sh) and a test build swaps it in.
    /** The panel behind each column and its buttons, times their size in the bar. */
    private static const PANEL:Number = 1.6;
    /** The chat log drawer at the top, times its size. */
    private static const DRAWER:Number = 1.6;
    /** Buttons at the top of each column; the rest go at the bottom. */
    private static const TOP:int = 3;
    /** Stage pixels between buttons, the panel's ends and its rim; NaN: as far as a button was from the bar's rim. */
    private static const GAP:Number = NaN;
    /** Stage pixels between one button and the next; NaN: as in the bar (tighter than to the rim). */
    private static const BETWEEN:Number = NaN;
    /** Stage pixels each side needs beside the game, else the bar stays where it was. */
    private static const MIN_ROOM:Number = 40;
    /** Stage pixels between a button and its tooltip. */
    private static const HINT_GAP:Number = 4;
    /** Stage pixels between the rim and the game. */
    private static const MARGIN:Number = 3;

    private static const LEFT:Array = ["puffle_btn", "emote_btn", "action_btn", "throw_btn", "safe_btn"];
    /** The chat box's send arrow first; the box shows at its place in the bar. */
    private static const RIGHT:Array = ["chat_mc", "player_btn", "buddy_btn", "home_btn", "help_btn"];
    /** The buttons that open a menu, the menu, and the interface's function that closes it. */
    private static const MENUS:Array = [
        ["emote_btn", "emote_menu_mc", "closeEmoteMenu"],
        ["action_btn", "action_menu_mc", "closeActionMenu"],
        ["safe_btn", "safe_menu_mc", "closeSafeMenu"]
    ];

    private var live:Boolean = true;
    /** Whether the bar is beside the game now. */
    private var beside:Boolean = false;
    private var chat:Boolean = false;
    private var dockId:Number = NaN;
    /** Where things were, by key (a part's name, `#i` for an icon, `chat#i`, `log_mc`): {x, y, sx, sy}. */
    private var placed:Object = {};
    /** Their paths now, by key. */
    private var paths:Object = {};
    private var copies:Array = [];
    /** Where each button is beside the game (stage): [name, x, y, w, h]. */
    private var rects:Array = [];
    /** A tap's button, and which menus were open before it. */
    private var tapped:String = null;
    private var wasOpen:Array = null;
    private var timer:Timer = new Timer(1000);
    /** Where the tooltip was put last (its x, y) and the button it's for, while it shows. */
    private var hintAt:Array = null;
    private var stageHeight:Number = 480;
    /** What `arrange` lifted, and the open menus lifted with it now. */
    private var liftedBase:Array = [];
    private var liftedMenus:String = "";

    public function SideBar() {
        ExternalInterface.addCallback("glacier_pointer_up", pointerUp);
        ExternalInterface.addCallback("glacier_pointer_done", pointerDone);
        ExternalInterface.addCallback("glacier_back", back);
        ExternalInterface.addCallback("glacier_unload_side_bar", unload);
        timer.addEventListener(TimerEvent.TIMER, function(e:TimerEvent):void { arrange(); });
        timer.start();
        addEventListener(Event.ENTER_FRAME, placeHint);
        addEventListener(Event.ENTER_FRAME, placeMenus);
        addEventListener(Event.REMOVED_FROM_STAGE, function(e:Event):void { unload(); });
        arrange();
    }

    private static function bridge(op:String, ...args):* {
        return ExternalInterface.call.apply(null, ["glacier_avm1", op].concat(args));
    }

    private static function parentOf(path:String):String {
        return path.substring(0, path.lastIndexOf("/"));
    }

    private function unload():void {
        if (!live) return;
        restore();
        live = false;
        timer.stop();
    }

    private function back():Boolean {
        if (!live || !chat || !beside) return false;
        chat = false;
        arrange();
        return true;
    }

    private function hit(x:Number, y:Number):String {
        for each (var r:Array in rects) {
            if (x >= r[1] && x < r[1] + r[3] && y >= r[2] && y < r[2] + r[4]) return r[0];
        }
        return null;
    }

    private function openMenus():Array {
        var open:Array = [];
        var iface:String = paths["dock"] ? parentOf(paths["dock"]) : null;
        for each (var m:Array in MENUS) {
            var info:Object = iface ? bridge("info", iface + "/" + m[1]) : null;
            // Closed, a menu is on its first frame (`showEmoteMenu` and the like go on to another).
            open.push(info != null && info.visible && info.frame > 1);
        }
        return open;
    }

    private function pointerUp(x:Number, y:Number):void {
        tapped = live && beside ? hit(x, y) : null;
        wasOpen = tapped ? openMenus() : null;
    }

    /** After the tap: the send arrow shows or hides the chat box; a menu's button closes its menu if
     * it was open, and any other open menu if it opens its own. */
    private function pointerDone():void {
        var name:String = tapped;
        tapped = null;
        if (!live || name == null) return;
        if (name == "chat_mc") {
            chat = !chat;
            arrange();
            return;
        }
        var opensMenu:Boolean = false;
        for each (var m:Array in MENUS) if (m[0] == name) opensMenu = true;
        var iface:String = parentOf(paths["dock"]);
        for (var i:int = 0; i < MENUS.length; i++) {
            if (wasOpen[i] && (MENUS[i][0] == name || opensMenu)) bridge("call", parentOf(iface), MENUS[i][2]);
        }
    }

    private function remember(key:String, info:Object):void {
        paths[key] = info.path;
        if (!placed[key]) placed[key] = {x: info.x, y: info.y, sx: info.sx, sy: info.sy};
    }

    private function put(key:String, changes:Object):void {
        if (paths[key]) bridge("set", paths[key], changes);
    }

    /** The game's tooltip goes above the button it's for (`showHint`), then its bubble grows:
     * beside the game it goes beside the button instead, toward the game, each frame it shows. */
    private function placeHint(e:Event):void {
        if (!live || !beside || !paths["dock"] || rects.length == 0) return;
        var hint:String = parentOf(paths["dock"]) + "/hint_mc";
        var h:Object = bridge("info", hint);
        if (h == null || !h.visible || h.world[2] <= 0 || h.world[2] > 1e6) {
            hintAt = null;
            return;
        }
        // The button it's for: the nearest to where the game put it (the first frame it shows),
        // then the same one while its bubble grows.
        var hx:Number = h.world[0] + h.world[2] / 2, hy:Number = h.world[1] + h.world[3] / 2;
        if (hintAt && hintAt[2]) {
            hx = hintAt[2][1] + hintAt[2][3] / 2;
            hy = hintAt[2][2] + hintAt[2][4] / 2;
        }
        var near:Array = null, best:Number = Infinity;
        for each (var r:Array in rects) {
            var d:Number = Math.pow(r[1] + r[3] / 2 - hx, 2) + Math.pow(r[2] + r[4] / 2 - hy, 2);
            if (d < best) {
                best = d;
                near = r;
            }
        }
        var onLeft:Boolean = near[1] < 0;
        var tx:Number = onLeft ? near[1] + near[3] + HINT_GAP : near[1] - HINT_GAP - h.world[2];
        var ty:Number = Math.max(0, Math.min(stageHeight - h.world[3], near[2] + near[4] / 2 - h.world[3] / 2));
        var x:Number = h.x + tx - h.world[0], y:Number = h.y + ty - h.world[1];
        hintAt = [x, y, near];
        if (Math.abs(x - h.x) > 0.25 || Math.abs(y - h.y) > 0.25) bridge("set", hint, {x: x, y: y});
    }

    /** An open menu goes beside its button, toward the game: its top corner at the button's
     * (top-left at the button's top-right on the left), kept within the game's height. */
    private function placeMenus(e:Event):void {
        if (!live || !beside || !paths["dock"] || rects.length == 0) return;
        var iface:String = parentOf(paths["dock"]);
        var open:Array = [];
        for each (var m:Array in MENUS) {
            var path:String = iface + "/" + m[1];
            var menu:Object = bridge("info", path);
            if (menu == null || !menu.visible || menu.frame <= 1 || menu.world[2] <= 0 || menu.world[2] > 1e6) continue;
            open.push(path);
            remember(m[1], menu);
            var button:Array = null;
            for each (var r:Array in rects) if (r[0] == m[0]) button = r;
            if (button == null) continue;
            var w:Array = menu.world;
            var onLeft:Boolean = button[1] < 0;
            var tx:Number = onLeft ? button[1] + button[3] + HINT_GAP : button[1] - HINT_GAP - w[2];
            var ty:Number = Math.max(0, Math.min(stageHeight - w[3], button[2]));
            var x:Number = menu.x + tx - w[0], y:Number = menu.y + ty - w[1];
            if (Math.abs(x - menu.x) > 0.25 || Math.abs(y - menu.y) > 0.25) bridge("set", path, {x: x, y: y});
        }
        // Open menus reach beside the game: lifted (drawn and tapped there) while open.
        if (open.join() != liftedMenus) {
            liftedMenus = open.join();
            bridge("lift", liftedBase.concat(open));
        }
    }

    /** Everything back where it was. */
    private function restore():void {
        if (!beside) return;
        beside = false;
        for (var key:String in placed) {
            var p:Object = placed[key];
            // (A menu only where it was: whether it shows is the game's.)
            if (key.indexOf("_menu_mc") >= 0) put(key, {x: p.x, y: p.y});
            else put(key, {x: p.x, y: p.y, sx: p.sx, sy: p.sy, visible: true});
        }
        if (paths["background"]) bridge("set", paths["background"], {visible: true});
        hoverCloses(true);
        bridge("lift", []);
        rects = [];
    }

    /** Each menu has a large unseen `back_btn` around it that closes it once the pointer is over it:
     * beside the game the pointer crosses it on its way from the button, so there it is off. */
    private function hoverCloses(on:Boolean):void {
        if (!paths["dock"]) return;
        var iface:String = parentOf(paths["dock"]);
        for each (var m:Array in MENUS) bridge("set", iface + "/" + m[1] + "/back_btn", {visible: on});
    }

    /** A part's drawn box in its own space, scaled as it was: [x, y, w, h] (the chat box's: its arrow's). */
    private function box(info:Object, kids:Object):Array {
        var b:Array = info.bounds;
        if (info.name == "chat_mc" && kids.send_btn) {
            var s:Object = kids.send_btn;
            b = [s.x + s.bounds[0] * s.sx / 100, s.y + s.bounds[1] * s.sy / 100, s.bounds[2] * s.sx / 100, s.bounds[3] * s.sy / 100];
        }
        var p:Object = placed[info.name];
        return [b[0] * p.sx / 100, b[1] * p.sy / 100, b[2] * p.sx / 100, b[3] * p.sy / 100];
    }

    private function arrange():void {
        if (!live) return;
        var view:Object = bridge("view");
        var dock:String = bridge("find", "interface_mc", "dock_mc");
        if (view == null || dock == null) return;
        var W:Number = view.width, H:Number = view.height;
        // The player's choice (Settings > General > Bar ends): rounded ends, or none.
        var settings:Object = ExternalInterface.call("glacier_settings");
        var ends:Boolean = settings == null || settings.side_bar_ends !== false;
        stageHeight = H;
        var rooms:Array = [-view.left, view.right - W];
        if (Math.min(rooms[0], rooms[1]) < MIN_ROOM) {
            restore();
            return;
        }
        var dockInfo:Object = bridge("info", dock);
        if (dockInfo.id != dockId) {
            dockId = dockInfo.id;
            placed = {};
            paths = {};
            copies = [];
            bridge("clear_copies");
        }
        paths["dock"] = dock;
        var iface:String = parentOf(dock);
        var kids:Array = bridge("children", dock) as Array;
        var byName:Object = {};
        var icons:Array = [];
        var parts:Array = LEFT.concat(RIGHT);
        for (var i:int = 0; i < kids.length; i++) {
            var k:Object = kids[i];
            if (i == 0) {
                paths["background"] = k.path;
            } else if (k.name != null && parts.indexOf(k.name) >= 0) {
                byName[k.name] = k;
                remember(k.name, k);
            } else if (k.name != "btnRemove") {
                icons.push("#" + i);
                remember("#" + i, k);
            }
        }
        // The chat box's own background and field.
        var chatKids:Object = {};
        var boxKeys:Array = [];
        if (byName.chat_mc) {
            var ck:Array = bridge("children", byName.chat_mc.path) as Array;
            for (var j:int = 0; j < ck.length; j++) {
                var c:Object = ck[j];
                if (c.name) chatKids[c.name] = c;
                if ((c.name == null || c.name == "chat_input") && c.kind != "clip" && c.kind != "button") {
                    boxKeys.push("chat#" + j);
                    remember("chat#" + j, c);
                }
            }
        }
        var drawer:String = bridge("find", "interface_mc", "log_mc");
        if (drawer) remember("log_mc", bridge("info", drawer));
        beside = true;

        var lifted:Array = [];
        // The bar's own panel, stood upright behind each column: each column two ends (top,
        // bottom), each in two halves across: the inner one, with the rim, as large as the
        // drawer is drawn (its border as thick); the outer one stretched only across, out past
        // the window's edge. Copies on no render list, drawn only lifted.
        var bg:Object = bridge("info", paths["background"]);
        var b:Array = bg.bounds;
        var left:Number = b[0], top:Number = b[1], long:Number = b[2], thick:Number = b[3];
        while (copies.length < 12) {
            var copy:String = bridge("copy", paths["background"]);
            if (!copy) break;
            copies.push(copy);
        }
        bridge("set", paths["background"], {visible: false});
        // Each column: its centre, the buttons' scale, the gap.
        var columns:Array = [];
        var first:Object = byName[LEFT[0]];
        for (var side:int = 0; side < 2; side++) {
            var inner:Number = side == 0 ? 0 : W;
            var room:Number = rooms[side];
            var flip:Number = side == 0 ? -1 : 1;
            var size:Number = Math.min(PANEL, (room - 2 * MARGIN) / thick);
            var rim:Number = inner + MARGIN * flip;
            var gap:Number = GAP;
            if (isNaN(gap) && first) {
                var fb:Array = box(first, chatKids);
                gap = (placed[LEFT[0]].y + fb[1] - top) * size;
            }
            if (isNaN(gap)) gap = 6;
            // Between buttons: as the bar has its first two, edge to edge.
            var between:Number = BETWEEN;
            var second:Object = byName[LEFT[1]];
            if (isNaN(between) && first && second) {
                var sb:Array = box(second, chatKids);
                var ab:Array = box(first, chatKids);
                between = ((placed[LEFT[1]].x + sb[0]) - (placed[LEFT[0]].x + ab[0] + ab[2])) * size;
            }
            if (isNaN(between)) between = gap / 2;
            var half:Number = thick / 2;
            var shown:Number = Math.min(H / 2 / size, long / 2);
            // Pieces 0-1 the middle (behind), from the panel's straight middle stretched along the
            // whole column, for where the ends don't meet; 2-5 the ends (top, bottom).
            for (var piece:int = 0; piece < 6; piece++) {
                var path:String = copies[side * 6 + piece];
                if (!path) continue;
                var middle:Boolean = piece < 2;
                if (!middle && !ends) {
                    bridge("set", path, {visible: false});
                    continue;
                }
                var end:int = piece % 2;
                var outer:Boolean = middle ? piece == 1 : piece >= 4;
                var from:Number = outer ? top + half : top;
                var across:Number = outer ? Math.max(room - MARGIN - half * size + 4, half * size) / half : size;
                var at:Number = outer ? rim + flip * half * size : rim;
                var start:Number = middle ? left + long / 4 : end == 0 ? left : left + long - shown;
                var length:Number = middle ? long / 2 : shown;
                // The middle spans what the ends leave (a little under each), or all with no ends.
                var gapStart:Number = ends ? shown * size - 2 : 0;
                var gapLength:Number = ends ? H - 2 * shown * size + 4 : H;
                if (middle && gapLength <= 4) {
                    bridge("set", path, {visible: false});
                    continue;
                }
                var along:Number = middle ? gapLength / length : size;
                bridge("set", path, {
                    stage: true, visible: true,
                    scroll: [start, from, length, half],
                    matrix: [0, along, across * flip, 0, at, middle ? gapStart : end * (H - shown * size)]
                });
                lifted.push(path);
            }
            columns.push({rim: rim, flip: flip, size: size, gap: gap, between: between});
        }
        // The buttons: the first TOP from the top down, the rest from the bottom up, `gap` apart
        // and from the rim.
        rects = [];
        var moved:Object = {};
        for (side = 0; side < 2; side++) {
            var col:Object = columns[side];
            var names:Array = side == 0 ? LEFT : RIGHT;
            var y:Number = col.gap;
            var bottom:Number = H - col.gap;
            var order:Array = [];
            for (var n:int = 0; n < names.length; n++) order.push(n < TOP ? n : names.length - 1 - (n - TOP));
            for each (var index:int in order) {
                var name:String = names[index];
                var info:Object = byName[name];
                if (!info) continue;
                var bx:Array = box(info, chatKids);
                var s:Number = col.size;
                var w:Number = bx[2] * s, h:Number = bx[3] * s;
                var cx:Number = col.rim + col.flip * (col.gap + w / 2);
                var cy:Number;
                if (index < TOP) {
                    cy = y + h / 2;
                    y += h + col.between;
                } else {
                    cy = bottom - h / 2;
                    bottom -= h + col.between;
                }
                var p:Object = placed[name];
                var sx:Number = p.sx * s, sy:Number = p.sy * s;
                // Its origin, so its box's centre is at (cx, cy).
                var ox:Number = cx - (bx[0] + bx[2] / 2) * s;
                var oy:Number = cy - (bx[1] + bx[3] / 2) * s;
                bridge("set", info.path, {stage: true, x: ox, y: oy, sx: sx, sy: sy});
                moved[name] = {x: ox, y: oy, scale: s};
                lifted.push(info.path);
                rects.push([name, cx - w / 2, cy - h / 2, w, h]);
            }
        }
        // Icons go with the button they were over, as much larger (not ones parked elsewhere).
        for each (var key:String in icons) {
            var ip:Object = placed[key];
            var best:String = null;
            for each (var pn:String in parts) {
                if (pn == "chat_mc" || !placed[pn] || !moved[pn]) continue;
                if (Math.abs(placed[pn].x - ip.x) < 20 && Math.abs(placed[pn].y - ip.y) < 30 && (best == null || Math.abs(placed[pn].x - ip.x) < Math.abs(placed[best].x - ip.x))) best = pn;
            }
            if (!best) continue;
            var to:Object = moved[best];
            bridge("set", paths[key], {
                stage: true,
                x: to.x + (ip.x - placed[best].x) * to.scale,
                y: to.y + (ip.y - placed[best].y) * to.scale,
                sx: ip.sx * to.scale, sy: ip.sy * to.scale
            });
            lifted.push(paths[key]);
        }
        // The chat box shows where it was in the bar (stage), though the arrow it was beside isn't.
        if (byName.chat_mc) {
            var m:Array = dockInfo.matrix;
            var cp:Object = placed["chat_mc"];
            for each (var bk:String in boxKeys) {
                var o:Object = placed[bk];
                var dx:Number = cp.x + o.x * cp.sx / 100, dy:Number = cp.y + o.y * cp.sy / 100;
                var chatScale:Number = moved["chat_mc"] ? moved["chat_mc"].scale : 1;
                bridge("set", paths[bk], {
                    stage: true, visible: chat,
                    x: m[0] * dx + m[2] * dy + m[4], y: m[1] * dx + m[3] * dy + m[5],
                    sx: o.sx / chatScale, sy: o.sy / chatScale
                });
            }
        }
        if (drawer) put("log_mc", {sx: placed["log_mc"].sx * DRAWER, sy: placed["log_mc"].sy * DRAWER});
        hoverCloses(false);
        liftedBase = lifted;
        liftedMenus = "";
        bridge("lift", lifted);
        // The chat field has the keyboard while it shows.
        var field:String = byName.chat_mc ? byName.chat_mc.path + "/chat_input" : null;
        if (field) {
            var focused:* = bridge("focused");
            if (chat && focused == null) bridge("focus", field);
            else if (!chat && focused == field) bridge("focus", null);
        }
    }
}
}
