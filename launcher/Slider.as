package {
    import flash.display.DisplayObject;
    import flash.display.GradientType;
    import flash.display.Graphics;
    import flash.display.Sprite;
    import flash.events.Event;
    import flash.events.MouseEvent;
    import flash.geom.ColorTransform;
    import flash.geom.Matrix;
    import flash.geom.Rectangle;

    // A scrollbar beside a scrolled `view`: round arrow buttons at both ends (a `step` each)
    // and a handle to drag, rounded at both ends with three grip lines, all as wide as the dark
    // track they run along; in glacier's blue, lighter under the pointer and pressed
    // in when held. The mouse wheel scrolls too. It follows `content` as it
    // grows and the view as something else scrolls it (a log keeping to its end).
    public class Slider {
        public static const SIZE:Number = 20;
        public static function build(view:Sprite, content:DisplayObject, x:Number, y:Number, height:Number, step:Number,
                width:Number = SIZE):Sprite {
            const R:Number = width / 2, HANDLE:Number = Math.round(width * 1.3);
            var s:Sprite = new Sprite();
            s.x = x;
            s.y = y;
            var top:Number = width + 2, trackHeight:Number = height - 2 * (width + 2);
            // One channel from the top button to the bottom one, its ends under them.
            s.graphics.beginFill(Pieces.TRACK);
            s.graphics.drawRect(0, R, width, height - 2 * R);
            s.graphics.endFill();
            var handle:Sprite = new Sprite();
            drawHandle(handle.graphics, width, HANDLE);
            handle.buttonMode = true;
            states(handle);
            s.addChild(handle);
            var max:Function = function ():Number { return Math.max(0, content.height - view.scrollRect.height); };
            var place:Function = function ():void {
                var m:Number = max();
                handle.visible = m > 0;
                handle.y = top + (m ? (trackHeight - HANDLE) * Math.min(1, view.scrollRect.y / m) : 0);
            };
            var scrollTo:Function = function (to:Number):void {
                var r:Rectangle = view.scrollRect;
                r.y = Math.max(0, Math.min(max(), to));
                view.scrollRect = r;
                place();
            };
            s.addChild(arrow(R, R, width, false, function ():void { scrollTo(view.scrollRect.y - step); }));
            s.addChild(arrow(R, height - R, width, true, function ():void { scrollTo(view.scrollRect.y + step); }));
            var drag:Function = function (e:MouseEvent):void {
                scrollTo((s.mouseY - top - HANDLE / 2) / (trackHeight - HANDLE) * max());
            };
            var stop:Function = function (e:MouseEvent):void {
                s.stage.removeEventListener(MouseEvent.MOUSE_MOVE, drag);
                s.stage.removeEventListener(MouseEvent.MOUSE_UP, stop);
            };
            handle.addEventListener(MouseEvent.MOUSE_DOWN, function (e:MouseEvent):void {
                s.stage.addEventListener(MouseEvent.MOUSE_MOVE, drag);
                s.stage.addEventListener(MouseEvent.MOUSE_UP, stop);
            });
            view.addEventListener(MouseEvent.MOUSE_WHEEL, function (e:MouseEvent):void { scrollTo(view.scrollRect.y - e.delta * step / 3); });
            // Cheap, and only while shown: keeps up with content and scrolling done elsewhere.
            s.addEventListener(Event.ENTER_FRAME, function (e:Event):void { place(); });
            scrollTo(0);
            return s;
        }

        // A pill as wide as the track: the buttons' dark edge, rounded at both ends, their top-lit
        // gradient over a button's height, and three dark grip lines across the middle.
        private static function drawHandle(g:Graphics, width:Number, height:Number):void {
            g.beginFill(Pieces.EDGE);
            g.drawRoundRect(0, 0, width, height, width, width);
            var m:Matrix = new Matrix();
            m.createGradientBox(width - 4, width - 4, Math.PI / 2, 2, 2);
            g.beginGradientFill(GradientType.LINEAR, [0x5CC8F5, Pieces.BUTTON], [1, 1], [0, 255], m);
            g.drawRoundRect(2, 2, width - 4, height - 4, width - 4, width - 4);
            g.endFill();
            var lineW:Number = Math.round(width * 0.4), gap:Number = Math.max(3, Math.round(width / 7));
            g.lineStyle(1.5, Pieces.DARK);
            for (var i:int = -1; i <= 1; i++) {
                g.moveTo((width - lineW) / 2, height / 2 + i * gap);
                g.lineTo((width + lineW) / 2, height / 2 + i * gap);
            }
        }

        // Lighter under the pointer, darker and a pixel down while held.
        private static function states(b:Sprite):void {
            var over:Boolean, down:Boolean, baseY:Number = NaN;
            var show:Function = function ():void {
                var k:Number = down ? 0.82 : over ? 1.18 : 1;
                b.transform.colorTransform = new ColorTransform(k, k, k);
            };
            b.addEventListener(MouseEvent.ROLL_OVER, function (e:MouseEvent):void { over = true; show(); });
            b.addEventListener(MouseEvent.ROLL_OUT, function (e:MouseEvent):void { over = false; show(); });
            b.addEventListener(MouseEvent.MOUSE_DOWN, function (e:MouseEvent):void {
                down = true;
                show();
                b.stage.addEventListener(MouseEvent.MOUSE_UP, function up(e:MouseEvent):void {
                    b.stage.removeEventListener(MouseEvent.MOUSE_UP, up);
                    down = false;
                    show();
                });
            });
        }

        // The player card's round button: a dark edge, a top-lit gradient disc and a ring around
        // a white arrow.
        private static function arrow(x:Number, y:Number, width:Number, down:Boolean, click:Function):Sprite {
            var a:Sprite = new Sprite();
            var face:Sprite = new Sprite();
            var g:Graphics = face.graphics;
            const R:Number = width / 2;
            g.beginFill(Pieces.EDGE);
            g.drawCircle(0, 0, R);
            var m:Matrix = new Matrix();
            m.createGradientBox(2 * R - 4, 2 * R - 4, Math.PI / 2, -R + 2, -R + 2);
            g.beginGradientFill(GradientType.LINEAR, [0x5CC8F5, Pieces.BUTTON], [1, 1], [0, 255], m);
            g.drawCircle(0, 0, R - 2);
            g.endFill();
            g.lineStyle(1, Pieces.DARK, 0.6);
            g.drawCircle(0, 0, R * 0.62);
            g.lineStyle();
            g.beginFill(0xFFFFFF);
            var s:Number = down ? -1 : 1, k:Number = width / 24;
            g.moveTo(-4 * k, 2 * s * k);
            g.lineTo(4 * k, 2 * s * k);
            g.lineTo(0, -3.5 * s * k);
            g.endFill();
            a.addChild(face);
            a.x = x;
            a.y = y;
            a.buttonMode = true;
            a.mouseChildren = false;
            states(a);
            a.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { click(); });
            return a;
        }
    }
}
