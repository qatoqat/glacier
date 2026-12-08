package {
    import flash.display.CapsStyle;
    import flash.display.DisplayObject;
    import flash.display.Graphics;
    import flash.display.MovieClip;
    import flash.display.Sprite;
    import flash.events.MouseEvent;
    import flash.geom.Rectangle;

    // Window frames: the client's own prompt frame and close button where the client is loaded,
    // a drawn copy of them elsewhere (the launcher).
    public class Frames {
        // `promptAt(label)` makes a fresh client prompt at that frame label.
        public static function prompt(promptAt:Function, width:Number, height:Number, close:Function):Sprite {
            var w:Sprite = new Sprite();
            var input:MovieClip = promptAt("input");
            var button:DisplayObject = input.close_btn;
            var fb:Rectangle = input.getChildAt(1).getBounds(input);
            var cb:Rectangle = button.getBounds(input);
            w.addChild(nineSlice(function ():DisplayObject {
                return MovieClip(promptAt("input").getChildAt(1)).getChildAt(0);
            }, width, height));
            // At the same inset from the corner as in the client's own input prompt.
            w.addChild(place(button, width - (fb.right - cb.left), cb.top - fb.top));
            button.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { close(); });
            return w;
        }

        // The prompt frame's rims (white, dark, cyan) and fill, and its round close button.
        public static function drawn(width:Number, height:Number, close:Function):Sprite {
            var w:Sprite = new Sprite();
            var rims:Array = [0xFFFFFF, Pieces.DARK, 0x00CCFF, 0x0280CD];
            for (var i:int = 0; i < rims.length; i++) {
                w.graphics.beginFill(rims[i]);
                w.graphics.drawRoundRect(i * 2, i * 2, width - i * 4, height - i * 4, 44 - i * 4);
                w.graphics.endFill();
            }
            var button:Sprite = new Sprite();
            var g:Graphics = button.graphics;
            for each (var ring:Array in [[13, 0xFFFFFF], [11, Pieces.DARK], [9, 0x00CCFF], [7, 0x0280CD]]) {
                g.beginFill(ring[1]);
                g.drawCircle(0, 0, ring[0]);
                g.endFill();
            }
            g.lineStyle(2.5, 0xFFFFFF, 1, false, "normal", CapsStyle.ROUND);
            g.moveTo(-3.5, -3.5);
            g.lineTo(3.5, 3.5);
            g.moveTo(3.5, -3.5);
            g.lineTo(-3.5, 3.5);
            button.x = width - 24;
            button.y = 24;
            button.buttonMode = true;
            button.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { close(); });
            w.addChild(button);
            return w;
        }

        // Moves a part so its visible bounds start at x, y: the client's parts have their
        // registration points wherever the prompt's layout put them.
        private static function place(o:DisplayObject, x:Number, y:Number):DisplayObject {
            if (o.parent) o.parent.removeChild(o);
            o.x = 0;
            o.y = 0;
            var r:Rectangle = o.getBounds(o);
            o.x = x - r.x * o.scaleX;
            o.y = y - r.y * o.scaleY;
            return o;
        }

        // Ruffle keeps a clip's scale9Grid but doesn't scale by it, so the frame is cut into nine
        // clipped copies: corners at their size, edges stretched along one axis, the middle both.
        private static function nineSlice(part:Function, width:Number, height:Number):Sprite {
            var sample:DisplayObject = part();
            sample.scaleX = sample.scaleY = 1;
            var b:Rectangle = sample.getBounds(sample);
            var g:Rectangle = sample.scale9Grid || new Rectangle(b.x + b.width / 4, b.y + b.height / 4, b.width / 2, b.height / 2);
            var xs:Array = [b.left, g.left, g.right, b.right];
            var ys:Array = [b.top, g.top, g.bottom, b.bottom];
            var dx:Array = [0, g.left - b.left, width - (b.right - g.right), width];
            var dy:Array = [0, g.top - b.top, height - (b.bottom - g.bottom), height];
            var out:Sprite = new Sprite();
            // Filters reach past the shape, where the pieces are clipped, so they go on the whole.
            out.filters = sample.filters;
            // Edges that only touch can let what is behind through: the frame's colors under them. Not
            // an overlap, which would double the see-through outer rim.
            var back:Sprite = new Sprite();
            for each (var rim:Array in [[2.4, 0xFFFFFF], [4.2, Pieces.DARK], [5.8, 0x00CCFF], [7.2, 0x0280CD]]) {
                back.graphics.beginFill(rim[1]);
                back.graphics.drawRoundRect(rim[0], rim[0], width - 2 * rim[0], height - 2 * rim[0], 44 - 2 * rim[0]);
                back.graphics.endFill();
            }
            out.addChild(back);
            for (var row:int = 0; row < 3; row++) {
                for (var col:int = 0; col < 3; col++) {
                    var piece:DisplayObject = part();
                    if (piece.parent) piece.parent.removeChild(piece);
                    piece.scaleX = piece.scaleY = 1;
                    piece.filters = [];
                    piece.x = -xs[col];
                    piece.y = -ys[row];
                    var cell:Sprite = new Sprite();
                    cell.addChild(piece);
                    cell.scrollRect = new Rectangle(0, 0, xs[col + 1] - xs[col], ys[row + 1] - ys[row]);
                    cell.x = dx[col];
                    cell.y = dy[row];
                    cell.scaleX = (dx[col + 1] - dx[col]) / (xs[col + 1] - xs[col]);
                    cell.scaleY = (dy[row + 1] - dy[row]) / (ys[row + 1] - ys[row]);
                    out.addChild(cell);
                }
            }
            return out;
        }
    }
}
