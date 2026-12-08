package {
    import flash.display.GradientType;
    import flash.display.Graphics;
    import flash.display.CapsStyle;
    import flash.display.Loader;
    import flash.display.DisplayObject;
    import flash.display.Shape;
    import flash.display.Sprite;
    import flash.display.StageAlign;
    import flash.display.StageScaleMode;
    import flash.events.Event;
    import flash.events.IOErrorEvent;
    import flash.events.MouseEvent;
    import flash.external.ExternalInterface;
    import flash.filters.GlowFilter;
    import flash.geom.Matrix;
    import flash.net.URLRequest;
    import flash.text.TextField;
    import flash.text.TextFormat;

    // Server picker shown before any game client, styled after Club Penguin's server list and
    // login form. Fonts are the server's (cpCCComicrazyBoldItal, Arial) when the host has them
    // cached, otherwise the default sans. The host passes `n`, `name0`, `media0`, … and
    // optionally `error` or `note`; picks go back through ExternalInterface. In a browser
    // (web/page) it also passes `web`, the page's scheme, and `sockets0`, …, and sends changed
    // lists through glacier_servers. A page can't measure pings, so it shows none.
    public class Launcher extends Sprite {
        // The client's own 19:12 ratio (760×480), so the window fits both without bars.
        private static const W:int = 950;
        private static const H:int = 600;
        private static const ROW_W:int = 600;
        private static const ROW_H:int = 56;
        private static const MAX_ROWS:int = 6;
        private static const TITLE_FONT:String = "cpCCComicrazyBoldItal";
        private static const TEXT_FONT:String = "Arial";

        private var list:Sprite;
        private var web:String;
        private var form:AddServerForm;
        private var footer:TextField;
        private var status:TextField;
        // Offers a newer glacier, at the top right.
        private var update:Sprite;
        // Set by the first pick; the host then loads the server and later picks are ignored.
        private var busy:Boolean = false;
        // Per server row: its name label, moved right when the server's icon shows, and the icon.
        private var rowLabels:Array = [];
        private var rowIcons:Array = [];
        private var rowPings:Array = [];

        public function Launcher() {
            drawBackground(graphics);
            // Icons fetched while the launcher is up arrive later.
            if (ExternalInterface.available) {
                ExternalInterface.addCallback("glacier_icon", showIcon);
                ExternalInterface.addCallback("glacier_ping", showPing);
                ExternalInterface.addCallback("glacier_say", function (message:String):void { status.text = message; });
                ExternalInterface.addCallback("glacier_servers", build);
                ExternalInterface.addCallback("glacier_update", showUpdate);
            }
            build(loaderInfo.parameters);
        }

        private function build(params:Object):void {
            while (numChildren > 0) removeChildAt(0);
            stage.scaleMode = StageScaleMode.SHOW_ALL;
            stage.align = "";
            busy = false;
            rowLabels = [];
            rowIcons = [];
            rowPings = [];
            list = new Sprite();
            web = params.web || "";
            var servers:Array = [];
            for (var n:int = 0; n < int(params.n); n++) {
                servers.push({ name: params["name" + n], media: params["media" + n], addr: params["addr" + n], icon: params["icon" + n],
                    sockets: params["sockets" + n] || "" });
            }
            buildList(servers);
            form = new AddServerForm(W, web, text, title, function (typed:String, name:String, sockets:String):void {
                if (begin(name || typed) && ExternalInterface.available) ExternalInterface.call("glacier_connect", typed, name, sockets);
            }, function (index:int, typed:String, name:String, sockets:String):void {
                if (!busy && ExternalInterface.available) ExternalInterface.call("glacier_edit", index, typed, name, sockets);
            }, function (index:int):void { if (!busy) call("glacier_forget", index); },
            function (message:String):void { status.text = message; }, function ():void {
                status.text = "";
                show(list);
            });
            addChild(list);
            addChild(form);

            footer = text("", 17, 0xFFFFFF, 0, H - 46, W, "center");
            addChild(footer);
            status = text(params.error || params.note || "", 16, params.error ? 0xFFCC00 : 0xFFFFFF, 0, H - 76, W, "center");
            addChild(status);
            if (!ExternalInterface.available) {
                status.text = "This player has no host bridge, so servers can't be opened.";
            }
            update = new Sprite();
            addChild(update);
            showUpdate(params.update || "", false);
            // A browser's host gives back what it couldn't take; its other errors are about a saved server.
            if (params.typed) form.load(-1, params.typed_name, params.typed, params.typed_sockets, true);
            show(params.error && (!web || params.typed) ? form : list);
        }

        // `working`: it is being installed, and no server can be picked.
        private function showUpdate(label:String, working:Boolean):void {
            // A server is loading: its cover is up.
            if (busy && !update.numChildren) return;
            while (update.numChildren > 0) update.removeChildAt(0);
            busy = working;
            if (!label) return;
            var button:Sprite = new Sprite();
            button.graphics.lineStyle(4, 0x34B4F8);
            button.graphics.beginFill(working ? 0x00529B : 0x0280CD);
            button.graphics.drawRoundRect(0, 0, 200, 44, 44, 44);
            button.graphics.endFill();
            button.addChild(text(label, 19, 0xFFFFFF, 0, 8, 200, "center"));
            button.x = W - 200 - 26;
            button.y = 26;
            button.mouseChildren = false;
            button.buttonMode = !working;
            button.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void {
                if (busy) return;
                status.text = "";
                showUpdate("Updating…", true);
                call("glacier_update", true);
            });
            update.addChild(button);
        }

        private function show(view:Sprite):void {
            list.visible = view == list;
            form.visible = view == form;
            footer.text = "";
            if (view == form) form.focus();
        }

        // Also behind the connecting screen (LoadingCover), whose stage has the same shape, scaled.
        public static function drawBackground(g:Graphics, scale:Number = 1):void {
            var w:Number = W * scale, h:Number = H * scale;
            g.beginFill(0x22A4F3);
            // Far past the stage: a window of another shape shows more around it.
            g.drawRect(-4 * w, -4 * h, 9 * w, 9 * h);
            g.endFill();
            var m:Matrix = new Matrix();
            m.createGradientBox(w * 1.1, h * 1.25, 0, -w * 0.05, -h * 0.2);
            g.beginGradientFill(GradientType.RADIAL, [0x0280CD, 0x016BB6, 0x00529B], [1, 1, 1], [0, 140, 255], m);
            g.drawRoundRect(5 * scale, 5 * scale, w - 10 * scale, h - 10 * scale, 22 * scale, 22 * scale);
            g.endFill();
        }

        private function buildList(servers:Array):void {
            list.addChild(title("SELECT A SERVER", 60));
            var x:int = (W - ROW_W) / 2;
            var y:int = 140;
            for (var i:int = 0; i < Math.min(servers.length, MAX_ROWS); i++) {
                list.addChild(serverRow(i, servers[i], x, y));
                y += ROW_H + 12;
            }
            var add:Sprite = row("+  Add new server", x, y, 0xBFE6FF);
            add.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { if (!busy) { form.load(-1, "", "", ""); show(form); } });
            list.addChild(add);
        }

        private function row(label:String, x:int, y:int, color:uint):Sprite {
            var r:Sprite = new Sprite();
            r.x = x;
            r.y = y;
            paintRow(r, false);
            r.addChild(text(label, 30, color, 30, 8, ROW_W - 90, "left"));
            r.buttonMode = true;
            r.mouseChildren = false;
            r.addEventListener(MouseEvent.ROLL_OVER, function (e:MouseEvent):void { paintRow(r, true); });
            r.addEventListener(MouseEvent.ROLL_OUT, function (e:MouseEvent):void { paintRow(r, false); });
            return r;
        }

        // The server's favicon at the row's left, like the client's own server list icons.
        private function showIcon(index:int, url:String):void {
            var label:DisplayObject = rowLabels[index];
            if (!label) return;
            var icon:Loader = new Loader();
            icon.contentLoaderInfo.addEventListener(Event.COMPLETE, function (e:Event):void {
                // Tight like the client's server list: three quarters of the row, near its edge.
                icon.width = icon.height = 42;
                icon.x = 13;
                icon.y = (ROW_H - 42) / 2;
                if (rowIcons[index]) label.parent.removeChild(rowIcons[index]);
                rowIcons[index] = icon;
                label.parent.addChild(icon);
                label.x = 62;
            });
            icon.contentLoaderInfo.addEventListener(IOErrorEvent.IO_ERROR, function (e:IOErrorEvent):void {});
            icon.load(new URLRequest(url));
        }

        private function showPing(index:int, ms:int):void {
            if (rowPings[index]) rowPings[index].text = ms < 0 ? "—" : ms + " ms";
        }

        private function paintRow(r:Sprite, hot:Boolean):void {
            r.graphics.clear();
            r.graphics.lineStyle(5, hot ? 0x34B4F8 : 0x0280CD);
            r.graphics.beginFill(0x00529B);
            r.graphics.drawRoundRect(0, 0, ROW_W, ROW_H, ROW_H, ROW_H);
            r.graphics.endFill();
        }

        private function serverRow(index:int, server:Object, x:int, y:int):Sprite {
            var holder:Sprite = new Sprite();
            var r:Sprite = row(server.name, x, y, 0xFFFFFF);
            rowLabels[index] = r.getChildAt(0);
            // Clear of the ping on the right.
            TextField(r.getChildAt(0)).width = ROW_W - 290;
            if (server.icon) showIcon(index, server.icon);
            r.addEventListener(MouseEvent.ROLL_OVER, function (e:MouseEvent):void { footer.text = server.media; });
            r.addEventListener(MouseEvent.ROLL_OUT, function (e:MouseEvent):void { footer.text = ""; });
            r.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void {
                if (begin(server.name)) call("glacier_connect", index);
            });
            holder.addChild(r);

            // Latency to the server, left of the edit button; "—" until measured or when unreachable.
            var ping:TextField = text(web ? "" : "—", 30, 0xFFFFFF, x + ROW_W - 215, y + 8, 140, "right");
            ping.alpha = 0.7;
            ping.mouseEnabled = false;
            rowPings[index] = ping;
            holder.addChild(ping);

            // A drawn pencil, centred in the row, with a wide hit area around it.
            var edit:Sprite = new Sprite();
            edit.graphics.beginFill(0xFFFFFF, 0.001);
            edit.graphics.drawRect(0, 0, 60, ROW_H);
            edit.graphics.endFill();
            // Upright then tilted: eraser band, body, and a pointed tip.
            var pencil:Shape = new Shape();
            pencil.graphics.beginFill(0xFFFFFF);
            pencil.graphics.drawRoundRect(-3.5, -11, 7, 4, 2, 2);
            pencil.graphics.drawRect(-3.5, -5.5, 7, 11);
            pencil.graphics.moveTo(-3.5, 6.5);
            pencil.graphics.lineTo(3.5, 6.5);
            pencil.graphics.lineTo(0, 11.5);
            pencil.graphics.lineTo(-3.5, 6.5);
            pencil.graphics.endFill();
            pencil.rotation = 45;
            pencil.x = 30;
            pencil.y = ROW_H / 2;
            edit.addChild(pencil);
            edit.x = x + ROW_W - 70;
            edit.y = y;
            edit.buttonMode = true;
            edit.mouseChildren = false;
            // Dimmed until pointed at, so it doesn't compete with the server's name.
            edit.alpha = 0.45;
            edit.addEventListener(MouseEvent.ROLL_OVER, function (e:MouseEvent):void {
                edit.alpha = 1;
                footer.text = "Edit " + server.name;
            });
            edit.addEventListener(MouseEvent.ROLL_OUT, function (e:MouseEvent):void {
                edit.alpha = 0.45;
                footer.text = "";
            });
            edit.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void {
                if (busy) return;
                form.load(index, server.name, server.addr, server.sockets);
                show(form);
            });
            holder.addChild(edit);
            return holder;
        }

        // Laid out like the login form: black label, dark pill field, glossy button, Back link.
        private function title(label:String, y:int):TextField {
            // Sized like the client's own "YOUR SUGGESTED SERVERS".
            var t:TextField = text(label, 28, 0xFFFFFF, 0, y, W, "center", TITLE_FONT);
            t.filters = [new GlowFilter(0x000000, 1, 5, 5, 14)];
            return t;
        }

        // Locks the launcher (later picks are ignored) and covers it while the server loads.
        private function begin(label:String):Boolean {
            if (busy) return false;
            busy = true;
            LoadingCover.show(this, label, text);
            return true;
        }

        private function call(name:String, arg:*):void {
            if (ExternalInterface.available) ExternalInterface.call(name, arg);
        }

        private function text(value:String, size:int, color:uint, x:Number, y:Number, w:Number,
                              align:String, font:String = TEXT_FONT):TextField {
            var t:TextField = new TextField();
            var f:TextFormat = new TextFormat(font, size, color);
            f.align = align;
            t.defaultTextFormat = f;
            t.selectable = false;
            t.text = value;
            t.x = x;
            t.y = y;
            t.width = w;
            t.height = Math.ceil(size * 1.45) + 4;
            return t;
        }
    }
}
