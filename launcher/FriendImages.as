package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.DisplayObject;
    import flash.display.Loader;
    import flash.events.Event;
    import flash.utils.ByteArray;

    // The web friends panel's own icons (the best-friend sun and star markers), which glacier
    // reads from the server's content/images.jsonp and hands over as base64 PNGs; `ready` is
    // called as each one is decoded, to redraw the panel with it.
    public class FriendImages {
        private static var images:Object = {};
        private static const CHARS:String = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

        public static function load(pngs:Object, ready:Function):void {
            for (var name:String in pngs) {
                decode(name, String(pngs[name]), ready);
            }
        }

        // The icon `name` at `size` pixels, centred on (0, 0) if `centred`; null until loaded.
        public static function icon(name:String, size:Number, centred:Boolean = false):DisplayObject {
            var data:BitmapData = images[name];
            if (!data) return null;
            var b:Bitmap = new Bitmap(data, "auto", true);
            b.scaleX = b.scaleY = size / Math.max(data.width, data.height);
            if (centred) {
                b.x = -b.width / 2;
                b.y = -b.height / 2;
            }
            return b;
        }

        private static function decode(name:String, base64:String, ready:Function):void {
            var loader:Loader = new Loader();
            loader.contentLoaderInfo.addEventListener(Event.COMPLETE, function (e:Event):void {
                var bitmap:Bitmap = loader.content as Bitmap;
                if (bitmap) {
                    images[name] = bitmap.bitmapData;
                    ready();
                }
            });
            loader.loadBytes(bytes(base64));
        }

        private static function bytes(base64:String):ByteArray {
            var out:ByteArray = new ByteArray();
            var buffer:int = 0, bits:int = 0;
            for (var i:int = 0; i < base64.length; i++) {
                var v:int = CHARS.indexOf(base64.charAt(i));
                if (v < 0) continue;
                buffer = (buffer << 6) | v;
                bits += 6;
                if (bits >= 8) {
                    bits -= 8;
                    out.writeByte((buffer >> bits) & 0xFF);
                }
            }
            out.position = 0;
            return out;
        }
    }
}
