package {
    import flash.display.Graphics;
    import flash.display.Sprite;
    import flash.events.Event;
    import flash.events.KeyboardEvent;
    import flash.events.MouseEvent;
    import flash.text.TextField;
    import flash.text.TextFieldType;
    import flash.text.TextFormat;
    import flash.ui.Keyboard;

    // The buddy panel's name search: an "Enter Name" field with a Find pill at the bottom, and
    // above it the answer: matching friends, a penguin found by the game with an Add button, or
    // a message. The panel is rebuilt as the roster changes, so the typed name is kept here.
    public class Search {
        private static const Y:Number = BuddyPanel.H - 40, BOX_H:Number = 100;
        // The field and its Find pill (50 wide) span the panel between its side gaps.
        private static const FIELD_W:Number = BuddyPanel.W - 2 * BuddyPanel.GAP - 50 - 6;
        private static var typed:String = "";
        private static var focused:Boolean;

        public static function field(act:Function):Sprite {
            var row:Sprite = new Sprite();
            var g:Graphics = row.graphics;
            g.beginFill(Pieces.DARK);
            g.drawRoundRect(0, 0, FIELD_W, 26, 26);
            g.beginFill(0xFFFFFF);
            g.drawRoundRect(2, 2, FIELD_W - 4, 22, 22);
            g.endFill();
            var input:TextField = new TextField();
            input.type = TextFieldType.INPUT;
            input.defaultTextFormat = new TextFormat(Pieces.TEXT_FONT, 12, 0x000000);
            input.x = 10;
            input.y = 4;
            input.width = FIELD_W - 18;
            input.height = 18;
            input.maxChars = 20;
            input.text = typed;
            var hint:TextField = Pieces.text("Enter Name", 10, 4, FIELD_W - 18, 12, 0x8FA9BF);
            hint.visible = !typed.length;
            var find:Function = function ():void {
                var name:String = input.text.replace(/^\s+|\s+$/g, "");
                if (name.length) act("find", name);
            };
            input.addEventListener(Event.CHANGE, function (e:Event):void {
                typed = input.text;
                hint.visible = !typed.length;
            });
            input.addEventListener(KeyboardEvent.KEY_DOWN, function (e:KeyboardEvent):void {
                if (e.keyCode == Keyboard.ENTER) find();
            });
            input.addEventListener(MouseEvent.MOUSE_DOWN, function (e:MouseEvent):void {
                input.stage.focus = input;
                focused = true;
            });
            input.addEventListener(Event.ADDED_TO_STAGE, function (e:Event):void {
                if (!focused) return;
                input.stage.focus = input;
                input.setSelection(typed.length, typed.length);
            });
            input.addEventListener("focusOut", function (e:Event):void { focused = false; });
            row.addChild(input);
            row.addChild(hint);
            var go:Sprite = Pieces.pill("Find", 50, 26, "button", find);
            go.x = FIELD_W + 6;
            row.addChild(go);
            row.x = BuddyPanel.GAP;
            row.y = Y;
            return row;
        }

        // {status: "friends", list} | {status: "found", id, swid, name, avatar}
        // | {status: "friend" | "missing" | "searching" | "sent", name}
        public static function result(r:Object, act:Function):Sprite {
            var box:Sprite = new Sprite();
            box.graphics.beginFill(Pieces.PANEL);
            box.graphics.drawRoundRect(0, 0, BuddyPanel.W - 20, BOX_H, 24);
            box.graphics.endFill();
            if (r.status == "friends") {
                for (var i:int = 0; i < Math.min(r.list.length, 3); i++) {
                    box.addChild(person(r.list[i], 14 + i * 74, act));
                }
            } else if (r.status == "found") {
                box.addChild(person(r, 14, act));
                var add:Sprite = Pieces.pill("Add as friend", 116, 30, "button", function ():void { act("request", r.swid || r.id); });
                add.x = 92;
                add.y = 30;
                box.addChild(add);
            } else {
                var messages:Object = {
                    friend: r.name + " is already your friend.",
                    missing: "No penguin called " + r.name + ".",
                    searching: "Looking for " + r.name + "…",
                    sent: "Friend request sent to " + r.name + "."
                };
                box.addChild(Pieces.text(messages[r.status] || "", 10, 38, BuddyPanel.W - 40, 12, 0xFFFFFF, "center"));
            }
            box.addChild(dismiss(BuddyPanel.W - 34, 12, function ():void { act("dismiss", ""); }));
            box.x = 10;
            box.y = Y - BOX_H - 6;
            return box;
        }

        private static function person(p:Object, x:Number, act:Function):Sprite {
            var s:Sprite = new Sprite();
            var t:Sprite = BuddyPanel.tile(p.avatar, 56, p.online === false);
            t.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { act("card", p.id); });
            s.addChild(t);
            s.addChild(Pieces.text(p.name, -8, 58, 72, 10, 0xFFFFFF, "center", Pieces.TEXT_FONT, true));
            s.x = x;
            s.y = 12;
            return s;
        }

        private static function dismiss(x:Number, y:Number, click:Function):Sprite {
            var d:Sprite = new Sprite();
            var g:Graphics = d.graphics;
            g.beginFill(Pieces.EDGE);
            g.drawCircle(0, 0, 9);
            g.beginFill(Pieces.BUTTON);
            g.drawCircle(0, 0, 7);
            g.endFill();
            g.lineStyle(2, 0xFFFFFF);
            g.moveTo(-3, -3);
            g.lineTo(3, 3);
            g.moveTo(3, -3);
            g.lineTo(-3, 3);
            d.x = x;
            d.y = y;
            d.buttonMode = true;
            d.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { click(); });
            return d;
        }
    }
}
