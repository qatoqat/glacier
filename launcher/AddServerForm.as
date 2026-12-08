package {
    import flash.display.GradientType;
    import flash.display.Sprite;
    import flash.events.Event;
    import flash.events.KeyboardEvent;
    import flash.events.MouseEvent;
    import flash.filters.GlowFilter;
    import flash.geom.Matrix;
    import flash.text.TextField;
    import flash.text.TextFieldType;
    import flash.text.TextFormat;
    import flash.ui.Keyboard;

    // The launcher's Add a Server page, laid out like Club Penguin's login form: black labels,
    // dark pill fields, the glossy blue button and a Back link. `connect(address, name)` gets a
    // typed address, `say(message)` a complaint about it, and `back()` the Back link. `load()`
    // turns it into the edit page of a saved server: `save(index, address, name)` takes the
    // changes and `forget(index)` the Remove server link, after a confirm. In a browser (`web`, the
    // page's scheme) a server also has WebSocket addresses, the last argument of both: found by its
    // address, so only shown when that fails, or to edit them.
    public class AddServerForm extends Sprite {
        private var text:Function;
        private var connect:Function;
        private var say:Function;
        private var nameInput:TextField;
        private var input:TextField;
        private var socketsInput:TextField;
        // The labelled inputs, moved up to make room for the WebSockets when editing.
        private var fields:Sprite = new Sprite();
        private var sockets:Sprite = new Sprite();
        private var into:Sprite = fields;
        private var help:TextField;
        private var heading:TextField;
        private var goLabel:TextField;
        private var save:Function;
        private var forget:Function;
        // The saved server being edited, or -1 when adding one.
        private var index:int = -1;
        private var removeLink:Sprite;
        private var confirm:Sprite;

        public function AddServerForm(width:int, web:String, text:Function, title:Function, connect:Function, save:Function,
                                      forget:Function, say:Function, back:Function) {
            this.text = text;
            this.connect = connect;
            this.save = save;
            this.forget = forget;
            this.say = say;
            heading = title("ADD A SERVER", 60);
            addChild(heading);
            addChild(fields);
            var x:int = 330;
            var y:int = 160;
            nameInput = field("Server name:", "Optional, e.g. Club Penguin Zero", x, y);
            input = field("Server address:", "e.g. play.cpzero.net", x, y + 64);
            if (web) {
                into = sockets;
                socketsInput = field("WebSockets:", "host:6112=wss://host/login …", x, y + 128);
                fields.addChild(sockets);
            }
            help = text("The address you play at in a browser. Glacier finds the rest.", 15, 0xFFFFFF, x, 276, 560, "left");
            addChild(help);
            var go:Sprite = glossyButton("CONNECT", 230, 62);
            go.x = (width - 230) / 2;
            go.y = 320;
            goLabel = go.getChildAt(0) as TextField;
            go.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { submit(); });
            addChild(go);

            var backButton:Sprite = new Sprite();
            backButton.addChild(text("Back", 22, 0xFFFFFF, (width - 120) / 2, 430, 120, "center"));
            backButton.buttonMode = true;
            backButton.mouseChildren = false;
            backButton.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { back(); });
            addChild(backButton);

            removeLink = link("Remove server", (width - 240) / 2, 392, 240, "center", function ():void {
                removeLink.visible = false;
                confirm.visible = true;
            });
            addChild(removeLink);
            confirm = new Sprite();
            confirm.addChild(text("Remove this server?", 18, 0xFFCC00, 293, 392, 190, "left"));
            confirm.addChild(link("Yes, remove", 493, 392, 110, "left", function ():void { forget(index); }));
            confirm.addChild(link("Cancel", 623, 392, 70, "left", function ():void { load(index, nameInput.text, input.text, socketsInput ? socketsInput.text : ""); }));
            addChild(confirm);
            load(-1, "", "", "");
        }

        // Shows the form empty to add a server, or filled in to edit server `at`. `ask`: also for
        // the WebSockets of a new one.
        public function load(at:int, name:String, address:String, sockets:String, ask:Boolean = false):void {
            index = at;
            heading.text = at < 0 ? "ADD A SERVER" : "EDIT SERVER";
            goLabel.text = at < 0 ? "CONNECT" : "SAVE";
            nameInput.text = name;
            input.text = address;
            nameInput.dispatchEvent(new Event("change"));
            input.dispatchEvent(new Event("change"));
            this.sockets.visible = at >= 0 || ask;
            fields.y = socketsInput && this.sockets.visible ? -54 : 0;
            help.visible = fields.y == 0;
            if (socketsInput) {
                socketsInput.text = sockets;
                socketsInput.dispatchEvent(new Event("change"));
            }
            removeLink.visible = at >= 0;
            confirm.visible = false;
        }

        private function link(label:String, x:int, y:int, w:int, align:String, click:Function):Sprite {
            var l:Sprite = new Sprite();
            l.addChild(text(label, 18, 0xFFFFFF, x, y, w, align));
            l.buttonMode = true;
            l.mouseChildren = false;
            l.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { click(); });
            return l;
        }

        public function focus():void {
            if (stage) stage.focus = input;
        }

        private function submit():void {
            var typed:String = input.text.replace(/^\s+|\s+$/g, "");
            if (typed.length == 0) {
                say("Type a server address first.");
                return;
            }
            say("");
            var name:String = nameInput.text.replace(/^\s+|\s+$/g, "");
            var sockets:String = socketsInput ? socketsInput.text : "";
            if (index < 0) connect(typed, name, sockets);
            else save(index, typed, name, sockets);
        }

        // A labelled dark pill input like the login form's, with a grey hint while it is empty;
        // Enter connects.
        private function field(label:String, hintText:String, x:int, y:int):TextField {
            into.addChild(text(label, 20, 0x000000, x - 200, y + 10, 190, "right"));
            var box:Sprite = new Sprite();
            box.graphics.lineStyle(3, 0x00529B);
            box.graphics.beginFill(0x003366);
            box.graphics.drawRoundRect(0, 0, 330, 44, 44, 44);
            box.graphics.endFill();
            box.x = x;
            box.y = y;
            into.addChild(box);
            var t:TextField = new TextField();
            t.type = TextFieldType.INPUT;
            t.defaultTextFormat = new TextFormat("Arial", 20, 0xFFFFFF);
            t.x = x + 18;
            t.y = y + 9;
            t.width = 296;
            t.height = 30;
            t.addEventListener(KeyboardEvent.KEY_DOWN, function (e:KeyboardEvent):void {
                if (e.keyCode == Keyboard.ENTER) submit();
            });
            into.addChild(t);
            var hint:TextField = text(hintText, 20, 0x4F7FA8, x + 18, y + 9, 296, "left");
            hint.mouseEnabled = false;
            into.addChild(hint);
            t.addEventListener("change", function (e:Object):void { hint.visible = t.text.length == 0; });
            return t;
        }

        // The login screen's blue button: dark outer ring, cyan inner line, glossy gradient body.
        private function glossyButton(label:String, w:int, h:int):Sprite {
            var b:Sprite = new Sprite();
            b.graphics.beginFill(0x003366);
            b.graphics.drawRoundRect(0, 0, w, h, h * 0.7, h * 0.7);
            b.graphics.endFill();
            b.graphics.beginFill(0x00CCFF);
            b.graphics.drawRoundRect(3, 3, w - 6, h - 6, h * 0.6, h * 0.6);
            b.graphics.endFill();
            var m:Matrix = new Matrix();
            m.createGradientBox(w - 8, h - 8, Math.PI / 2, 4, 4);
            b.graphics.beginGradientFill(GradientType.LINEAR, [0x48AAEF, 0x0053B1, 0x0166C9, 0x038FE2],
                [1, 1, 1, 1], [0, 120, 170, 255], m);
            b.graphics.drawRoundRect(4, 4, w - 8, h - 8, h * 0.55, h * 0.55);
            b.graphics.endFill();
            var t:TextField = text(label, 30, 0xFFFFFF, 0, (h - 44) / 2, w, "center", "cpCCComicrazyBoldItal");
            t.filters = [new GlowFilter(0x000000, 1, 4, 4, 12)];
            b.addChild(t);
            b.buttonMode = true;
            b.mouseChildren = false;
            b.addEventListener(MouseEvent.ROLL_OVER, function (e:MouseEvent):void { b.alpha = 0.9; });
            b.addEventListener(MouseEvent.ROLL_OUT, function (e:MouseEvent):void { b.alpha = 1; });
            return b;
        }
    }
}
