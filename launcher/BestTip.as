package {
    import flash.display.DisplayObject;
    import flash.display.GradientType;
    import flash.display.Graphics;
    import flash.display.Sprite;
    import flash.events.MouseEvent;
    import flash.geom.Matrix;
    import flash.text.TextField;

    // The friends panel's "Choose your best friends" tip, as on the client's web panel: a pale
    // bubble with a cyan rim and its triangular tail pointing up at the first tile, its sun,
    // the line in dark bold, and a small close button. Shown while no best friend is set,
    // until closed (for this run).
    public class BestTip {
        public static var dismissed:Boolean;
        // The tail: TAIL_W wide and TAIL_H tall, its base on the straight part of the top edge (past
        // the corner's radius, CORNER / 2), its tip TAIL_TIP from the bubble's left edge.
        private static const W:Number = 188, H:Number = 62, RIM:uint = 0x35C6F4, CORNER:Number = 16;
        // The tip leans left over the base's start, so the bubble can sit right of what it points at.
        private static const TAIL_W:Number = 26, TAIL_H:Number = 14, TAIL_BASE:Number = CORNER / 2 + 1, TAIL_TIP:Number = TAIL_BASE + 5;

        // (x, y): where the tail's tip goes.
        public static function build(x:Number, y:Number):Sprite {
            var tip:Sprite = new Sprite();
            var g:Graphics = tip.graphics;
            // The web panel's tail: a solid rim-coloured triangle standing on the bubble's top edge.
            g.beginFill(RIM);
            g.moveTo(TAIL_BASE, 1);
            g.lineTo(TAIL_TIP, -TAIL_H);
            g.lineTo(TAIL_BASE + TAIL_W, 1);
            g.endFill();
            g.lineStyle(3, RIM);
            g.beginFill(0xF4FBFF);
            g.drawRoundRect(0, 0, W, H, CORNER);
            g.endFill();
            g.lineStyle();
            // The web panel's own sun when the server has it.
            var real:DisplayObject = FriendImages.icon("D_F_BestFriendIcon48", 40, true);
            var icon:DisplayObject = real || sun(0, 0);
            icon.x += 30;
            icon.y += H / 2;
            tip.addChild(icon);
            var text:TextField = Pieces.text("Choose your\nbest friends", 54, 0, W - 74, 13, 0x111111, "left", Pieces.TEXT_FONT, true);
            text.multiline = true;
            text.height = text.textHeight + 6;
            text.y = (H - text.height) / 2;
            tip.addChild(text);
            var close:Sprite = closeButton();
            close.x = W - 14;
            close.y = 13;
            close.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void {
                dismissed = true;
                if (tip.parent) tip.parent.removeChild(tip);
            });
            tip.addChild(close);
            tip.x = x - TAIL_TIP;
            tip.y = y + TAIL_H;
            return tip;
        }

        // Yellow to orange, with pointed rays.
        private static function sun(cx:Number, cy:Number):Sprite {
            var s:Sprite = new Sprite();
            var g:Graphics = s.graphics;
            g.beginFill(0xF7A41D);
            for (var i:int = 0; i < 12; i++) {
                var a:Number = i * Math.PI / 6, w:Number = 0.17;
                g.moveTo(Math.cos(a - w) * 11, Math.sin(a - w) * 11);
                g.lineTo(Math.cos(a) * 19, Math.sin(a) * 19);
                g.lineTo(Math.cos(a + w) * 11, Math.sin(a + w) * 11);
            }
            g.endFill();
            var m:Matrix = new Matrix();
            m.createGradientBox(26, 26, Math.PI / 4, -13, -13);
            g.beginGradientFill(GradientType.LINEAR, [0xFFE45C, 0xF7A41D], [1, 1], [0, 255], m);
            g.drawCircle(0, 0, 12);
            g.endFill();
            s.x = cx;
            s.y = cy;
            return s;
        }

        public static function closeButton():Sprite {
            var c:Sprite = new Sprite();
            var g:Graphics = c.graphics;
            g.lineStyle(1.5, RIM);
            g.beginFill(0xFFFFFF);
            g.drawCircle(0, 0, 7);
            g.endFill();
            g.lineStyle(1.5, RIM);
            g.moveTo(-2.5, -2.5);
            g.lineTo(2.5, 2.5);
            g.moveTo(2.5, -2.5);
            g.lineTo(-2.5, 2.5);
            c.buttonMode = true;
            return c;
        }
    }
}
