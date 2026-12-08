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
        // The frames made from the client's prompts. The client keeps every prompt ever made (and so
        // all it can reach), and those are run each frame, so a closed window's frame is used again.
        private static const made:Array = [];

        // `promptAt(label)` makes a fresh client prompt at that frame label.
        public static function prompt(promptAt:Function, width:Number, height:Number, close:Function):Sprite {
            var frame:Object;
            for each (var free:Object in made) {
                if (!free.slices.stage) frame = free;
            }
            if (!frame) {
                frame = make(promptAt);
                made.push(frame);
            }
            frame.close = close;
            layOut(frame, width, height);
            var w:Sprite = new Sprite();
            w.addChild(frame.slices);
            // At the same inset from the corner as in the client's own input prompt.
            w.addChild(place(frame.button, width - frame.inset, frame.top));
            return w;
        }

        private static function make(promptAt:Function):Object {
            var input:MovieClip = promptAt("input");
            var button:DisplayObject = input.close_btn;
            var fb:Rectangle = input.getChildAt(1).getBounds(input);
            var cb:Rectangle = button.getBounds(input);
            var frame:Object = nineSlice(function ():DisplayObject {
                return MovieClip(promptAt("input").getChildAt(1)).getChildAt(0);
            });
            frame.button = button;
            frame.inset = fb.right - cb.left;
            frame.top = cb.top - fb.top;
            button.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void { frame.close(); });
            return frame;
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
        private static function nineSlice(part:Function):Object {
            var out:Sprite = new Sprite();
            var back:Sprite = new Sprite();
            out.addChild(back);
            var cells:Array = [];
            var b:Rectangle, g:Rectangle;
            for (var i:int = 0; i < 9; i++) {
                var piece:DisplayObject = part();
                if (piece.parent) piece.parent.removeChild(piece);
                piece.scaleX = piece.scaleY = 1;
                if (!b) {
                    b = piece.getBounds(piece);
                    g = piece.scale9Grid || new Rectangle(b.x + b.width / 4, b.y + b.height / 4, b.width / 2, b.height / 2);
                    // Filters reach past the shape, where the pieces are clipped, so they go on the whole.
                    out.filters = piece.filters;
                }
                piece.filters = [];
                var cell:Sprite = new Sprite();
                cell.addChild(piece);
                cells.push(cell);
                out.addChild(cell);
            }
            return { slices: out, back: back, cells: cells, xs: [b.left, g.left, g.right, b.right], ys: [b.top, g.top, g.bottom, b.bottom] };
        }

        private static function layOut(frame:Object, width:Number, height:Number):void {
            var xs:Array = frame.xs, ys:Array = frame.ys;
            var dx:Array = [0, xs[1] - xs[0], width - (xs[3] - xs[2]), width];
            var dy:Array = [0, ys[1] - ys[0], height - (ys[3] - ys[2]), height];
            // Edges that only touch can let what is behind through: the frame's colors under them. Not
            // an overlap, which would double the see-through outer rim.
            var under:Graphics = frame.back.graphics;
            under.clear();
            for each (var rim:Array in [[2.4, 0xFFFFFF], [4.2, Pieces.DARK], [5.8, 0x00CCFF], [7.2, 0x0280CD]]) {
                under.beginFill(rim[1]);
                under.drawRoundRect(rim[0], rim[0], width - 2 * rim[0], height - 2 * rim[0], 44 - 2 * rim[0]);
                under.endFill();
            }
            for (var i:int = 0; i < 9; i++) {
                var col:int = i % 3, row:int = i / 3;
                var cell:Sprite = frame.cells[i];
                var piece:DisplayObject = cell.getChildAt(0);
                piece.x = -xs[col];
                piece.y = -ys[row];
                cell.scrollRect = new Rectangle(0, 0, xs[col + 1] - xs[col], ys[row + 1] - ys[row]);
                cell.x = dx[col];
                cell.y = dy[row];
                cell.scaleX = (dx[col + 1] - dx[col]) / (xs[col + 1] - xs[col]);
                cell.scaleY = (dy[row + 1] - dy[row]) / (ys[row + 1] - ys[row]);
            }
        }
    }
}
