package {
    import flash.display.DisplayObject;
    import flash.display.Sprite;
    import flash.events.MouseEvent;
    import flash.filters.DropShadowFilter;
    import flash.text.TextField;

    // A right-click menu: rows with the label on the left and its shortcut on the right, a light
    // band under the pointer, disabled rows dimmed, separators between groups; dark text on the
    // client's bright blue with a white outline. Closed by a choice or a press anywhere else.
    public class PopupMenu {
        private static const W:Number = 168, ROW:Number = 26, PAD:Number = 6, GAP:Number = 9;
        private static const FILL:uint = 0x1C9BEF, HOVER:uint = 0x8ED2FA, TEXT:uint = 0x062B4F, SHORTCUT:uint = 0x1F4F7E;

        // `items`: [label, shortcut, action, enabled] for a row, null for a separator.
        public static function show(parent:Sprite, x:Number, y:Number, items:Array):void {
            var m:Sprite = new Sprite();
            var close:Function = function (e:MouseEvent = null):void {
                if (e && m.contains(e.target as DisplayObject)) return;
                parent.stage.removeEventListener(MouseEvent.MOUSE_DOWN, close);
                if (m.parent) m.parent.removeChild(m);
            };
            var top:Number = PAD;
            var separators:Array = [];
            for each (var item:Array in items) {
                if (!item) {
                    separators.push(top + GAP / 2);
                    top += GAP;
                    continue;
                }
                var r:Sprite = row(item[0], item[1], item[3] !== false, item[2], close);
                r.y = top;
                m.addChild(r);
                top += ROW;
            }
            var height:Number = top + PAD;
            // Under the rows: the outlined background and the separators.
            var back:Sprite = new Sprite();
            back.graphics.lineStyle(2, 0xFFFFFF);
            back.graphics.beginFill(FILL);
            back.graphics.drawRoundRect(0, 0, W, height, 14);
            back.graphics.endFill();
            back.graphics.lineStyle(1, TEXT, 0.3);
            for each (var lineY:Number in separators) {
                back.graphics.moveTo(10, lineY);
                back.graphics.lineTo(W - 10, lineY);
            }
            m.addChildAt(back, 0);
            m.filters = [new DropShadowFilter(3, 90, 0x002244, 0.4, 8, 8)];
            m.x = Math.min(x, parent.width / parent.scaleX - W - 4);
            m.y = y;
            parent.addChild(m);
            parent.stage.addEventListener(MouseEvent.MOUSE_DOWN, close);
        }

        private static function row(label:String, shortcut:String, enabled:Boolean, action:Function, close:Function):Sprite {
            var r:Sprite = new Sprite();
            var band:Function = function (on:Boolean):void {
                r.graphics.clear();
                r.graphics.beginFill(on ? HOVER : 0, on ? 1 : 0.001);
                r.graphics.drawRoundRect(4, 0, W - 8, ROW, 10);
                r.graphics.endFill();
            };
            band(false);
            var name:TextField = Pieces.text(label, 14, 0, W - 80, 13, TEXT);
            name.y = (ROW - name.height) / 2;
            r.addChild(name);
            if (shortcut) {
                var keys:TextField = Pieces.text(shortcut, W - 84, 0, 72, 12, SHORTCUT, "right");
                keys.y = (ROW - keys.height) / 2;
                r.addChild(keys);
            }
            r.mouseChildren = false;
            if (!enabled) {
                r.alpha = 0.45;
                return r;
            }
            r.buttonMode = true;
            r.addEventListener(MouseEvent.ROLL_OVER, function (e:MouseEvent):void { band(true); });
            r.addEventListener(MouseEvent.ROLL_OUT, function (e:MouseEvent):void { band(false); });
            r.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void {
                action();
                close();
            });
            return r;
        }
    }
}
