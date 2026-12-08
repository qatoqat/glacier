package {
    import flash.display.Sprite;
    import flash.events.KeyboardEvent;
    import flash.events.MouseEvent;
    import flash.events.TimerEvent;
    import flash.geom.Rectangle;
    import flash.system.System;
    import flash.text.TextField;
    import flash.text.TextFormat;
    import flash.utils.Timer;

    // The console window's log: columns for the time, the type (on the All tab only; the other
    // tabs are one type) and the message, each in its own colour, a long message wrapping under
    // its own column. Kept current every second while the window is up, except while text is
    // selected, and scrolled to the end unless scrolled up. Text can be selected and copied:
    // Ctrl+C, Ctrl+A, or the right-click menu (PopupMenu). The Errors and Warnings tabs carry
    // count badges.
    public class Console {
        private static const TIME:Number = 62, TYPE:Number = 50;
        private static const TIME_COLOR:String = "#86B4DC", TEXT_COLOR:String = "#FFFFFF";
        private static const TYPE_COLORS:Object = {
            ERROR: "#FF8A80", WARN: "#FFD166", INFO: "#9BE59B", DEBUG: "#9FC9EA", TRACE: "#B0B8C0"
        };

        public static function field(width:Number):TextField {
            var t:TextField = new TextField();
            t.defaultTextFormat = new TextFormat(Pieces.TEXT_FONT, 11, 0xFFFFFF);
            t.multiline = true;
            t.wordWrap = true;
            t.selectable = true;
            t.alwaysShowSelection = true;
            t.width = width;
            return t;
        }

        // `entries()` gives [time, type, message] lists, oldest first; `counts()` {error, warn},
        // shown through `badges` (setters by the same keys).
        public static function follow(window:Sprite, log:TextField, panel:Sprite, entries:Function, showType:Boolean,
                counts:Function, badges:Object):void {
            var view:Sprite = Sprite(panel.getChildByName("view"));
            var shown:String = null;
            var update:Function = function (first:Boolean):void {
                var n:Object = counts() || {};
                for (var key:String in badges) badges[key](int(n[key]));
                if (!first && log.selectionBeginIndex != log.selectionEndIndex) return;
                var html:String = render(entries() || [], showType);
                if (html == shown) return;
                shown = html;
                var r:Rectangle = view.scrollRect;
                var atEnd:Boolean = first || r.y >= log.height - r.height - 4;
                log.htmlText = html;
                log.height = log.textHeight + 6;
                if (atEnd) {
                    r.y = Math.max(0, log.height - r.height);
                    view.scrollRect = r;
                }
            };
            update(true);
            var timer:Timer = new Timer(1000);
            timer.addEventListener(TimerEvent.TIMER, function (e:TimerEvent):void {
                if (!window.stage) return timer.stop();
                update(false);
            });
            timer.start();

            var selectAll:Function = function ():void { log.setSelection(0, log.length); };
            var copy:Function = function ():void {
                if (log.selectedText.length) System.setClipboard(log.selectedText);
            };
            log.addEventListener(KeyboardEvent.KEY_DOWN, function (e:KeyboardEvent):void {
                if (e.ctrlKey && e.keyCode == 65) selectAll();
                if (e.ctrlKey && e.keyCode == 67) copy();
            });
            log.addEventListener("rightMouseDown", function (e:MouseEvent):void {
                PopupMenu.show(window, window.mouseX, window.mouseY, [
                    ["Copy", "Ctrl+C", copy, log.selectionBeginIndex != log.selectionEndIndex],
                    null,
                    ["Select All", "Ctrl+A", selectAll]
                ]);
            });
        }

        // A count badge for a tab's corner: a white number on `color` with a white outline,
        // "99+" past 99, hidden at 0. Returns its setter.
        public static function badge(parent:Sprite, x:Number, y:Number, color:uint):Function {
            var b:Sprite = new Sprite();
            b.x = x;
            b.y = y;
            b.mouseEnabled = b.mouseChildren = false;
            parent.addChild(b);
            var shown:int = -1;
            return function (count:int):void {
                if (count == shown) return;
                shown = count;
                b.visible = count > 0;
                while (b.numChildren) b.removeChildAt(0);
                var label:TextField = Pieces.text(count > 99 ? "99+" : String(count), 0, 0, 40, 11);
                label.width = label.textWidth + 4;
                var w:Number = Math.max(20, label.width + 10);
                b.graphics.clear();
                b.graphics.lineStyle(2, 0xFFFFFF);
                b.graphics.beginFill(color);
                b.graphics.drawRoundRect(-w / 2, -10, w, 20, 20);
                b.graphics.endFill();
                label.x = -label.width / 2;
                label.y = -label.height / 2;
                b.addChild(label);
            };
        }

        private static function render(entries:Array, showType:Boolean):String {
            var column:Number = TIME + (showType ? TYPE : 0);
            var stops:String = showType ? TIME + "," + (TIME + TYPE) : String(TIME);
            var html:String = "<textformat tabstops='" + stops + "' blockindent='" + column + "' indent='-" + column + "'>";
            if (!entries.length) return html + "<p><font color='#BFE6FF'>Nothing logged yet.</font></p></textformat>";
            for each (var e:Array in entries) {
                html += "<p><font color='" + TIME_COLOR + "'>" + e[0] + "</font>\t";
                if (showType) html += "<font color='" + (TYPE_COLORS[e[1]] || TEXT_COLOR) + "'>" + e[1] + "</font>\t";
                html += "<font color='" + TEXT_COLOR + "'>" + escape(e[2]) + "</font></p>";
            }
            return html + "</textformat>";
        }

        private static function escape(text:String):String {
            return text.split("&").join("&amp;").split("<").join("&lt;").split(">").join("&gt;");
        }
    }
}
