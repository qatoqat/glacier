package {
    import flash.display.DisplayObject;
    import flash.display.Graphics;
    import flash.display.Sprite;
    import flash.events.MouseEvent;
    import flash.filters.BitmapFilterQuality;
    import flash.filters.GlowFilter;
    import flash.geom.Rectangle;
    import flash.text.TextField;
    import flash.text.TextFormat;

    // Controls in the look of the client's settings windows: pill buttons and tabs, the dark
    // panel rows sit in, and its scrollbar. Colours are sampled from the client.
    public class Pieces {
        public static const DARK:uint = 0x003366;
        public static const EDGE:uint = 0x004077;
        public static const RIM:uint = 0x04B4EF;
        public static const BUTTON:uint = 0x1182CD;
        public static const SELECTED:uint = 0x0D4B87;
        public static const VALUE:uint = 0x0E3D6C;
        public static const PANEL:uint = 0x125BA4;
        public static const TRACK:uint = 0x06539A;
        // Device fonts from the server's font library, like the client's own windows; missing
        // ones fall back to the default sans.
        public static const TITLE_FONT:String = "cpCCComicrazyBoldItal";
        public static const TEXT_FONT:String = "Arial";
        /// Between a scroll panel and its scrollbar: as far as a window's close button is from
        /// the frame's inner rim.
        public static const SCROLL_GAP:Number = 8;

        public static function text(value:String, x:Number, y:Number, width:Number, size:Number, color:uint = 0xFFFFFF, align:String = "left", font:String = TEXT_FONT, bold:Boolean = false):TextField {
            // The server's font library has Arial's bold face as a font of its own.
            if (bold && font == TEXT_FONT) font = "ArialBold";
            var f:TextFormat = new TextFormat(font, size, color, bold);
            f.align = align;
            var t:TextField = new TextField();
            t.selectable = false;
            // Labels never take clicks, so they can't cover a button.
            t.mouseEnabled = false;
            t.defaultTextFormat = f;
            t.width = width;
            t.x = x;
            t.y = y;
            t.text = value;
            t.height = t.textHeight + 6;
            return t;
        }

        // The client's edged and rimmed rounded box, for drawn stand-ins of missing sprites.
        public static function roundBox(g:Graphics, width:Number, height:Number, fill:uint):void {
            var r:Number = Math.min(width, height) / 3;
            g.beginFill(EDGE);
            g.drawRoundRect(0, 0, width, height, r);
            g.beginFill(RIM);
            g.drawRoundRect(2, 2, width - 4, height - 4, r - 3);
            g.beginFill(fill);
            g.drawRoundRect(4, 4, width - 8, height - 8, r - 6);
            g.endFill();
        }

        // White, outlined in dark blue, in the client's comic title font.
        public static function title(value:String, width:Number):TextField {
            var t:TextField = text(value, 0, 16, width, 18, 0xFFFFFF, "center", TITLE_FONT);
            t.filters = [new GlowFilter(DARK, 1, 5, 5, 14, BitmapFilterQuality.HIGH)];
            return t;
        }

        // A pill: "button" and "selected" have the client's light rim, "value" is a plain dark one.
        public static function pill(label:String, width:Number, height:Number, kind:String, click:Function = null):Sprite {
            var p:Sprite = new Sprite();
            var g:Graphics = p.graphics;
            var r:Number = height;
            if (kind == "value") {
                g.beginFill(VALUE);
                g.drawRoundRect(0, 0, width, height, r);
            } else {
                g.beginFill(EDGE);
                g.drawRoundRect(0, 0, width, height, r);
                g.beginFill(RIM);
                g.drawRoundRect(2, 2, width - 4, height - 4, r - 4);
                g.beginFill(kind == "selected" ? SELECTED : BUTTON);
                g.drawRoundRect(4, 4, width - 8, height - 8, r - 8);
            }
            g.endFill();
            var t:TextField = text(label, 0, 0, width, Math.round(height * 0.42), 0xFFFFFF, "center");
            t.y = (height - t.height) / 2;
            p.addChild(t);
            if (click != null) {
                p.buttonMode = true;
                p.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { click(); });
                p.addEventListener(MouseEvent.ROLL_OVER, function (e:MouseEvent):void { p.alpha = 0.85; });
                p.addEventListener(MouseEvent.ROLL_OUT, function (e:MouseEvent):void { p.alpha = 1; });
            }
            return p;
        }

        // The dark rounded panel with `content` scrolled inside it (`plain`: no panel, the content
        // straight on the window), and the client's scrollbar (Slider) beside it.
        public static function scrollPanel(content:Sprite, width:Number, height:Number, plain:Boolean = false):Sprite {
            const PAD:Number = plain ? 0 : 12, STEP:Number = 46;
            var out:Sprite = new Sprite();
            // Even plain, the panel's area takes the mouse wheel.
            out.graphics.beginFill(PANEL, plain ? 0.001 : 1);
            out.graphics.drawRoundRect(0, 0, width, height, 36);
            out.graphics.endFill();
            var view:Sprite = new Sprite();
            view.name = "view";
            view.x = PAD;
            view.y = PAD;
            view.addChild(content);
            view.scrollRect = new Rectangle(0, 0, width - 2 * PAD, height - 2 * PAD);
            out.addChild(view);
            out.addChild(Slider.build(view, content, width + SCROLL_GAP, 0, height, STEP));
            // The wheel over the panel's padding too, not only over the view.
            out.addEventListener(MouseEvent.MOUSE_WHEEL, function (e:MouseEvent):void {
                if (e.target != view && !view.contains(e.target as DisplayObject)) view.dispatchEvent(e);
            });
            return out;
        }
    }
}
