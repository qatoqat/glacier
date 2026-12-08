package {
    import flash.display.Sprite;
    import flash.events.MouseEvent;
    import flash.external.ExternalInterface;
    import flash.geom.Rectangle;

    // The buddy panel's state on the stage: the roster, the last search, where it was dragged
    // to. Opened and closed by the client's own buddy button (glacier_buddies), in a game only
    // (`frame(onClose)` gives null elsewhere), below glacier's windows, dragged by its header.
    public class Buddies {
        private var host:Sprite;
        private var frame:Function;
        private var panel:Sprite;
        private var roster:Object;
        private var result:Object;
        private var at:Rectangle = new Rectangle(760 - 32 - BuddyPanel.W, 30);

        public function Buddies(host:Sprite, frame:Function) {
            this.host = host;
            this.frame = frame;
        }

        // Draws the panel again if it is open (new icons arrived).
        public function refresh():void {
            if (panel) show(true);
        }

        public function update(data:Object):void {
            roster = data;
            if (panel) show(true);
        }

        // The game's answer to a search; servers that don't search send no name back.
        public function found(answer:Object):void {
            if (!answer.name && result) answer.name = result.name;
            result = answer;
            if (panel) show(true);
        }

        public function show(open:Boolean):void {
            if (panel) host.removeChild(panel);
            panel = null;
            var f:Sprite = open ? frame(function ():void {
                result = null;
                show(false);
                ExternalInterface.call("glacier_buddy", "close", "");
            }) : null;
            if (!f) return;
            panel = BuddyPanel.build(f, roster, result, act);
            var handle:Sprite = new Sprite();
            handle.graphics.beginFill(0, 0.001);
            handle.graphics.drawRect(0, -18, BuddyPanel.W - 48, 56);
            handle.graphics.endFill();
            panel.addChild(handle);
            handle.addEventListener(MouseEvent.MOUSE_DOWN, drag);
            panel.x = at.x;
            panel.y = at.y;
            host.addChildAt(panel, 0);
        }

        private function drag(e:MouseEvent):void {
            panel.startDrag(false, new Rectangle(0, 18, 760 - BuddyPanel.W, 480 - BuddyPanel.H - 18));
            host.stage.addEventListener(MouseEvent.MOUSE_UP, function stop(e:MouseEvent):void {
                host.stage.removeEventListener(MouseEvent.MOUSE_UP, stop);
                if (!panel) return;
                panel.stopDrag();
                at.x = panel.x;
                at.y = panel.y;
            });
        }

        private function act(action:String, value:String):void {
            switch (action) {
                case "find":
                    return find(value);
                case "dismiss":
                    result = null;
                    return show(true);
                case "request":
                    ExternalInterface.call("glacier_buddy", "request", value);
                    result = { status: "sent", name: result ? result.name : "" };
                    return show(true);
                default:
                    ExternalInterface.call("glacier_buddy", action, value);
            }
        }

        // Friends whose names start with the typed text, as the client's own panel matched;
        // with none, the game looks the name up (glacier_found answers).
        private function find(name:String):void {
            var friends:Array = roster && roster.friends is Array ? roster.friends : [];
            var matches:Array = friends.filter(function (f:Object, ...rest):Boolean {
                return String(f.name).toLowerCase().indexOf(name.toLowerCase()) == 0;
            });
            if (matches.length) {
                result = { status: "friends", list: matches };
            } else {
                result = { status: "searching", name: name };
                ExternalInterface.call("glacier_buddy", "find", name);
            }
            show(true);
        }
    }
}
