package {
    import flash.display.DisplayObject;
    import flash.display.Graphics;
    import flash.display.Loader;
    import flash.events.Event;
    import flash.events.IOErrorEvent;
    import flash.net.URLRequest;
    import flash.display.Sprite;
    import flash.events.MouseEvent;
    import flash.external.ExternalInterface;
    import flash.text.TextField;
    import flash.utils.clearTimeout;
    import flash.utils.setTimeout;

    // The web friends panel's notices, above the client's friends button: a white bubble with a
    // cyan rim and its tail pointing down at the button, the penguin icon, the message, and a
    // close button. "request" asks Yes or No; a click elsewhere on it opens the friends panel.
    // One at a time, each for SHOW_MS, and only while the client's toolbar is up. As on the web
    // panel, kinds go in the order KINDS, and several waiting friends online or requests merge
    // into one ("3 Friends are online!", "You have 2 friend requests!"); a single one shows
    // that friend's avatar.
    public class Notice {
        private static const W:Number = 196, H:Number = 62, RIM:uint = 0x35C6F4, CORNER:Number = 16;
        private static const TAIL_W:Number = 28, TAIL_H:Number = 14, SHOW_MS:int = 10000;
        // The friends button's middle on the client's stage (third from the right in its toolbar),
        // and the tail's tip just above it.
        private static const BUTTON_X:Number = 571, TIP_Y:Number = 441;

        private var parent:Sprite;
        private static const KINDS:Array = ["accepted", "online", "request"];
        private var queue:Object = {accepted: [], online: [], request: []};
        private var shown:Sprite;
        private var timer:uint;
        private var hud:Boolean;

        public function Notice(parent:Sprite) {
            this.parent = parent;
        }

        // {kind: "request" | "accepted" | "online", id, name}
        public function add(notice:Object):void {
            if (queue[notice.kind]) queue[notice.kind].push(notice);
            next();
        }

        public function setHud(visible:Boolean):void {
            hud = visible;
            if (!hud) close(false);
            else next();
        }

        private function next():void {
            if (shown || !hud) return;
            for each (var kind:String in KINDS) {
                var waiting:Array = queue[kind];
                if (!waiting.length) continue;
                var merge:Boolean = waiting.length > 1 && kind != "accepted";
                var n:Object = merge ? {kind: kind, count: waiting.length} : waiting.shift();
                if (merge) waiting.length = 0;
                break;
            }
            if (!n) return;
            shown = bubble(n);
            parent.addChild(shown);
            timer = setTimeout(function ():void { close(true); }, SHOW_MS);
        }

        private function close(thenNext:Boolean):void {
            clearTimeout(timer);
            if (shown && shown.parent) shown.parent.removeChild(shown);
            shown = null;
            if (thenNext) next();
        }

        private function bubble(n:Object):Sprite {
            var b:Sprite = new Sprite();
            var g:Graphics = b.graphics;
            var tailX:Number = W / 2;
            g.beginFill(RIM);
            g.moveTo(tailX - TAIL_W / 2, H - 1);
            g.lineTo(tailX, H + TAIL_H);
            g.lineTo(tailX + TAIL_W / 2, H - 1);
            g.endFill();
            g.lineStyle(3, RIM);
            g.beginFill(0xF4FBFF);
            g.drawRoundRect(0, 0, W, H, CORNER);
            g.endFill();
            g.lineStyle();

            var icon:DisplayObject = FriendImages.icon("D_F_PenguinOn60", 44, true);
            if (icon) {
                icon.x += 28;
                icon.y += H / 2;
                b.addChild(icon);
            }
            if (n.avatar) avatar(b, n.avatar, icon);
            var lines:Array = n.count && n.kind == "online" ? [n.count + " Friends", "are online!"]
                : n.count ? ["You have " + n.count + " friend requests!"]
                : n.kind == "request" ? [n.name, "wants to be your friend!"]
                : n.kind == "online" ? [n.name, "is logged in!"]
                : ["You are now friends with " + n.name];
            var text:TextField = Pieces.text("", 54, 0, W - 74, 11, 0x111111);
            text.multiline = true;
            text.wordWrap = true;
            // The server's font library has Arial's bold face as a font of its own.
            text.htmlText = lines.length > 1
                ? "<font face='ArialBold'>" + escape(lines[0]) + "</font><br>" + escape(lines[1])
                : escape(lines[0]);
            text.height = text.textHeight + 6;
            var asks:Boolean = n.kind == "request" && !n.count;
            text.y = asks ? 6 : (H - text.height) / 2;
            b.addChild(text);
            if (asks) {
                b.addChild(choice("Yes", 58, function ():void { ExternalInterface.call("glacier_buddy", "accept", n.id); }));
                b.addChild(choice("No", 112, function ():void { ExternalInterface.call("glacier_buddy", "deny", n.id); }));
            }
            var x:Sprite = BestTip.closeButton();
            x.x = W - 14;
            x.y = 13;
            x.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void {
                e.stopPropagation();
                close(true);
            });
            b.addChild(x);
            b.buttonMode = true;
            b.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void {
                ExternalInterface.call("glacier_buddy", "open", "");
                close(true);
            });
            b.x = BUTTON_X - tailX;
            b.y = TIP_Y - TAIL_H - H;
            return b;
        }

        // The friend's own avatar in place of the penguin icon, once it has loaded.
        private static function avatar(b:Sprite, url:String, placeholder:DisplayObject):void {
            var loader:Loader = new Loader();
            loader.contentLoaderInfo.addEventListener(IOErrorEvent.IO_ERROR, function (e:IOErrorEvent):void {});
            loader.contentLoaderInfo.addEventListener(Event.COMPLETE, function (e:Event):void {
                var img:DisplayObject = loader.content;
                if (!img) return;
                var scale:Number = 46 / Math.max(img.width, img.height, 1);
                loader.scaleX = loader.scaleY = scale;
                loader.x = 28 - img.width * scale / 2;
                loader.y = H / 2 - img.height * scale / 2;
                if (img.hasOwnProperty("smoothing")) img["smoothing"] = true;
                if (placeholder && placeholder.parent) placeholder.parent.removeChild(placeholder);
                b.addChildAt(loader, 0);
            });
            loader.load(new URLRequest(url));
        }

        private function choice(label:String, x:Number, act:Function):Sprite {
            var p:Sprite = Pieces.pill(label, 46, 20, "button", function ():void {});
            p.x = x;
            p.y = H - 26;
            p.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void {
                e.stopPropagation();
                act();
                close(true);
            });
            return p;
        }

        private static function escape(s:String):String {
            return String(s).split("&").join("&amp;").split("<").join("&lt;").split(">").join("&gt;");
        }
    }
}
