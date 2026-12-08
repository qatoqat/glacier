package {
    import flash.display.Graphics;
    import flash.display.Sprite;
    import flash.events.MouseEvent;
    import flash.text.TextField;

    // A volume level, 0–100: a dark track filled up to the value, the client's round button as
    // the knob, and the value beside it. Dragging or clicking moves it; `change(value)` comes
    // once the mouse is let go. Dimmed while that sound is muted.
    public class Level {
        private static const TRACK_W:Number = 112, KNOB:Number = 11;

        // A slider for 0 to `max`, its value shown with `unit` beside it.
        public static function slider(value:int, dim:Boolean, change:Function, max:int = 100, unit:String = "%"):Sprite {
            var s:Sprite = new Sprite();
            var bar:Sprite = new Sprite();
            var knob:Sprite = new Sprite();
            for each (var ring:Array in [[KNOB, Pieces.EDGE], [KNOB - 2, Pieces.RIM], [KNOB - 4, Pieces.BUTTON]]) {
                knob.graphics.beginFill(ring[1]);
                knob.graphics.drawCircle(KNOB, KNOB, ring[0]);
            }
            knob.graphics.endFill();
            // Sized for the widest value before it is set.
            var label:TextField = Pieces.text("100%", TRACK_W + 2 * KNOB + 6, 8, 44, 14);
            s.addChild(bar);
            s.addChild(knob);
            s.addChild(label);
            var show:Function = function (v:int):void {
                value = Math.max(0, Math.min(max, v));
                var g:Graphics = bar.graphics;
                g.clear();
                g.beginFill(0, 0.001);
                g.drawRect(0, 0, TRACK_W + 2 * KNOB, 34);
                g.beginFill(Pieces.TRACK);
                g.drawRoundRect(KNOB, 12, TRACK_W, 10, 10);
                g.beginFill(Pieces.RIM);
                g.drawRoundRect(KNOB, 12, TRACK_W * value / max, 10, 10);
                g.endFill();
                knob.x = TRACK_W * value / max;
                knob.y = 17 - KNOB;
                label.text = value + unit;
            };
            var follow:Function = function (e:MouseEvent):void {
                show(Math.round((s.mouseX - KNOB) / TRACK_W * max));
            };
            var release:Function = function (e:MouseEvent):void {
                s.stage.removeEventListener(MouseEvent.MOUSE_MOVE, follow);
                s.stage.removeEventListener(MouseEvent.MOUSE_UP, release);
                change(value);
            };
            s.addEventListener(MouseEvent.MOUSE_DOWN, function (e:MouseEvent):void {
                // Not for the list it is in, which slides under a finger.
                e.stopPropagation();
                follow(e);
                s.stage.addEventListener(MouseEvent.MOUSE_MOVE, follow);
                s.stage.addEventListener(MouseEvent.MOUSE_UP, release);
            });
            s.buttonMode = true;
            s.alpha = dim ? 0.5 : 1;
            show(value);
            return s;
        }
    }
}
