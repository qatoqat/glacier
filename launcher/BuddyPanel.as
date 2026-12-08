package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.CapsStyle;
    import flash.display.DisplayObject;
    import flash.display.Graphics;
    import flash.display.Loader;
    import flash.display.Sprite;
    import flash.events.Event;
    import flash.events.IOErrorEvent;
    import flash.events.MouseEvent;
    import flash.geom.Rectangle;
    import flash.net.URLRequest;
    import flash.text.TextField;

    // The buddy list as a window like the client's player card (its frame, a grille tab on top,
    // dragged by the header): a 2-wide grid of avatar tiles with name and room or "Offline",
    // requests first, then a name search (Search). `data` is glacier's roster {friends, pending,
    // bestEnabled}; `result` the last search's answer {status, id, swid, name, avatar};
    // `act(action, value)` sends clicks back (card, best, accept, deny, find, request, dismiss).
    public class BuddyPanel {
        public static const W:Number = 250, H:Number = 400;
        // The grid's dark panel, as in glacier's settings; room above the first row's markers (TOP).
        // Gaps as on the player card: GAP from the window's edges, INNER between panel and scrollbar.
        public static const GAP:Number = 10;
        private static const INNER:Number = 6, PAD_X:Number = 4, PAD:Number = 6, CELL_W:Number = 98, CELL_H:Number = 104;
        private static const GRID_X:Number = GAP + PAD_X, GRID_Y:Number = 48, VIEW_H:Number = 3 * CELL_H - 8, TOP:Number = 6;
        private static const TILE:Number = 72, BLUE:uint = 0x6DABD7, MARK:Number = 18;

        public static function build(frame:Sprite, data:Object, result:Object, act:Function):Sprite {
            var friends:Array = data && data.friends is Array ? data.friends : [];
            var pending:Array = data && data.pending is Array ? data.pending : [];
            frame.addChildAt(tab(), 0);
            frame.addChild(title(friends.length));

            var grid:Sprite = new Sprite();
            var y:Number = 0;
            if (pending.length) {
                y = cells(grid, pending, y, function (e:Object, cell:Sprite):void {
                    cell.addChild(choice(true, CELL_W / 2 - 26, TILE + 16, function ():void { act("accept", e.id); }));
                    cell.addChild(choice(false, CELL_W / 2 + 4, TILE + 16, function ():void { act("deny", e.id); }));
                }, act);
            }
            if (!friends.length) {
                grid.addChild(Pieces.text("No friends yet. Find a penguin below, or click one and choose Add Buddy.", 4, y + 16, 2 * CELL_W - 8, 12, 0xFFFFFF, "center"));
            }
            cells(grid, friends, y, function (f:Object, cell:Sprite):void {
                var status:String = f.online ? f.room || "Online" : "Offline";
                cell.addChild(Pieces.text(status, 0, TILE + 16, CELL_W, 9, f.online ? 0xFFFFFF : BLUE, "center", Pieces.TEXT_FONT, true));
                if (data.bestEnabled) cell.addChild(best(f.best, function ():void { act("best", f.id); }));
            }, act);
            var panel:Sprite = new Sprite();
            panel.graphics.beginFill(Pieces.PANEL);
            panel.graphics.drawRoundRect(GAP, GRID_Y - PAD, 2 * CELL_W + 2 * PAD_X, VIEW_H + 2 * PAD, 24);
            panel.graphics.endFill();
            frame.addChild(panel);
            grid.y = TOP;
            var content:Sprite = new Sprite();
            content.addChild(grid);
            var view:Sprite = new Sprite();
            // Takes the mouse wheel between the tiles too.
            view.graphics.beginFill(0, 0.001);
            view.graphics.drawRect(0, 0, 2 * CELL_W, Math.max(grid.height + TOP, VIEW_H));
            view.graphics.endFill();
            view.addChild(content);
            view.scrollRect = new Rectangle(0, 0, 2 * CELL_W, VIEW_H);
            view.x = GRID_X;
            view.y = GRID_Y;
            frame.addChild(view);
            frame.addChild(Slider.build(view, content, GAP + 2 * CELL_W + 2 * PAD_X + INNER, GRID_Y - PAD, VIEW_H + 2 * PAD, CELL_H));
            var anyBest:Boolean = friends.some(function (f:Object, ...rest):Boolean { return f.best; });
            if (data.bestEnabled && friends.length && !anyBest && !BestTip.dismissed) {
                // Over the first tile, its tail pointing up at the tile, as on the web panel.
                // Its tail's tip just under the first tile's star (`best` puts it at 2, 2 + MARK / 2).
                frame.addChild(BestTip.build(GRID_X + (CELL_W - TILE) / 2 + 2, GRID_Y + TOP + 2 + MARK / 2 + 1));
            }
            if (result) frame.addChild(Search.result(result, act));
            frame.addChild(Search.field(act));
            return frame;
        }

        // The player card's tab above the frame's top edge: white, navy and cyan rims, a darker
        // blue body round a lighter centre, and its grille (cyan and black lines in a dark slot).
        private static function tab():Sprite {
            const TW:Number = 98, TH:Number = 26, R:Number = 13;
            var t:Sprite = new Sprite();
            var g:Graphics = t.graphics;
            var rims:Array = [[0, 0xFFFFFF], [1.6, 0x003366], [3.2, 0x00CCFF], [4.8, 0x00529B]];
            for each (var rim:Array in rims) {
                var i:Number = rim[0];
                g.beginFill(rim[1]);
                g.drawRoundRectComplex(i, i, TW - 2 * i, TH - i, R - i, R - i, 0, 0);
            }
            g.beginFill(0x0280CD);
            g.drawRoundRectComplex(11, 6, TW - 22, TH - 6, 8, 8, 0, 0);
            const SW:Number = 50, SH:Number = 8, SX:Number = (TW - SW) / 2, SY:Number = 7.5;
            g.beginFill(0x003340);
            g.drawRect(SX, SY, SW, SH);
            for (var x:Number = SX + 1; x < SX + SW - 1; x += 4) {
                g.beginFill(0x00CCFF);
                g.drawRect(x, SY, 0.9, SH);
                g.beginFill(0x000000);
                g.drawRect(x + 1.7, SY, 0.9, SH);
            }
            g.endFill();
            t.x = (W - TW) / 2;
            t.y = -20;
            return t;
        }

        // "Friends" centred on the window, the count after it.
        private static function title(count:int):Sprite {
            var t:Sprite = new Sprite();
            var name:TextField = Pieces.text("Friends", 0, 0, 120, 17, 0xFFFFFF, "left", Pieces.TEXT_FONT, true);
            name.width = name.textWidth + 6;
            t.addChild(name);
            t.addChild(Pieces.text("(" + count + ")", name.width, 3, 60, 12, BLUE, "left", Pieces.TEXT_FONT, true));
            t.x = (W - name.width) / 2;
            t.y = 11;
            t.mouseChildren = false;
            return t;
        }

        // Two to a row; `extra(entry, cell)` adds what goes under the name. Returns the next y.
        private static function cells(grid:Sprite, entries:Array, y:Number, extra:Function, act:Function):Number {
            for (var i:int = 0; i < entries.length; i++) {
                var e:Object = entries[i];
                var cell:Sprite = new Sprite();
                cell.x = (i % 2) * CELL_W;
                cell.y = y + int(i / 2) * CELL_H;
                var t:Sprite = tile(e.avatar, TILE, e.online === false);
                t.x = (CELL_W - TILE) / 2;
                t.addEventListener(MouseEvent.CLICK, function (id:String):Function {
                    return function (ev:MouseEvent):void { act("card", id); };
                }(e.id));
                cell.addChild(t);
                cell.addChild(Pieces.text(e.name, 0, TILE + 2, CELL_W, 11, 0xFFFFFF, "center", Pieces.TEXT_FONT, true));
                extra(e, cell);
                grid.addChild(cell);
            }
            return y + Math.ceil(entries.length / 2) * CELL_H;
        }

        // Avatars by address, and what to do with one still loading (for the tile that asked last:
        // those before it are gone).
        private static const avatars:Object = {};
        private static const wanted:Object = {};

        private static function withAvatar(url:String, show:Function):void {
            if (avatars[url]) {
                show(avatars[url]);
                return;
            }
            var loading:Boolean = wanted[url] != null;
            wanted[url] = show;
            if (loading) return;
            var loader:Loader = new Loader();
            loader.contentLoaderInfo.addEventListener(IOErrorEvent.IO_ERROR, function (e:IOErrorEvent):void { delete wanted[url]; });
            loader.contentLoaderInfo.addEventListener(Event.COMPLETE, function (e:Event):void {
                var ready:Function = wanted[url], image:Bitmap = loader.content as Bitmap;
                delete wanted[url];
                if (!image) return;
                avatars[url] = image.bitmapData;
                ready(image.bitmapData);
            });
            loader.load(new URLRequest(url));
        }

        // An avatar on a dark tile with a light rim, faded while offline.
        public static function tile(url:String, size:Number, offline:Boolean):Sprite {
            var t:Sprite = new Sprite();
            var g:Graphics = t.graphics;
            g.beginFill(0xBFE6FF);
            g.drawRoundRect(0, 0, size, size, 12);
            g.beginFill(0x0657A3);
            g.drawRoundRect(2, 2, size - 4, size - 4, 10);
            g.endFill();
            if (url) {
                var clip:Sprite = new Sprite();
                clip.scrollRect = new Rectangle(0, 0, size, size);
                t.addChild(clip);
                withAvatar(url, function (data:BitmapData):void {
                    var avatar:Bitmap = new Bitmap(data, "auto", true);
                    avatar.scaleX = avatar.scaleY = (size - 4) / Math.max(data.width, data.height, 1);
                    avatar.x = avatar.y = 2;
                    avatar.alpha = offline ? 0.5 : 1;
                    clip.addChild(avatar);
                });
            }
            t.buttonMode = true;
            t.mouseChildren = false;
            return t;
        }

        // The best-friend marker on a tile's corner, as on the client's web panel: a pale disc
        // with a dotted white rim, gold when a best friend.
        private static function best(on:Boolean, click:Function):Sprite {
            var b:Sprite = new Sprite();
            // The web panel's own star markers when the server has them.
            var real:DisplayObject = FriendImages.icon(on ? "D_F_StarIconOn" : "D_F_StarIconOff", MARK, true);
            if (real) b.addChild(real);
            else drawMark(b.graphics, on);
            b.x = (CELL_W - TILE) / 2 + 2;
            b.y = 2;
            b.buttonMode = true;
            b.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { click(); });
            return b;
        }

        private static function drawMark(g:Graphics, on:Boolean):void {
            g.beginFill(on ? 0xFFCC00 : 0x6DABD7, on ? 1 : 0.9);
            g.drawCircle(0, 0, 6);
            g.endFill();
            if (on) {
                g.lineStyle(1.5, 0xFFFFFF);
                g.drawCircle(0, 0, 6);
                return;
            }
            g.beginFill(0xFFFFFF);
            for (var i:int = 0; i < 12; i++) {
                g.drawCircle(Math.cos(i * Math.PI / 6) * 6, Math.sin(i * Math.PI / 6) * 6, 0.9);
            }
            g.endFill();
        }

        // A small round accept (tick) or deny (cross) button.
        public static function choice(accept:Boolean, x:Number, y:Number, click:Function):Sprite {
            var c:Sprite = new Sprite();
            var g:Graphics = c.graphics;
            g.beginFill(accept ? 0x2FA84F : 0xC0392B);
            g.drawCircle(11, 11, 11);
            g.endFill();
            g.lineStyle(2.5, 0xFFFFFF, 1, false, "normal", CapsStyle.ROUND);
            if (accept) {
                g.moveTo(6, 11);
                g.lineTo(10, 15);
                g.lineTo(16, 7);
            } else {
                g.moveTo(7, 7);
                g.lineTo(15, 15);
                g.moveTo(15, 7);
                g.lineTo(7, 15);
            }
            c.x = x;
            c.y = y;
            c.buttonMode = true;
            c.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { click(); });
            return c;
        }
    }
}
