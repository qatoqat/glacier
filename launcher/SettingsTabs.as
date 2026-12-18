package {
    import flash.display.Sprite;
    import flash.external.ExternalInterface;
    import flash.text.TextField;

    // The rows of the settings window's tabs, laid out like the client's settings: the label on
    // the left, its control on the right. A change goes to glacier (glacier_set), then `redraw`
    // shows the window again with the saved settings.
    public class SettingsTabs {
        public static const LIST:Array = [["general", "General"], ["graphics", "Graphics"], ["sound", "Sound"], ["performance", "Performance"]];
        private static const RENDERERS:Array = [["auto", "Auto"], ["vulkan", "Vulkan"], ["opengl", "OpenGL"], ["software", "Software"]];
        private static const ON_OFF:Array = [[true, "On"], [false, "Off"]];
        private static const ROW:Number = 50;

        private var width:Number;
        private var redraw:Function;

        public function SettingsTabs(width:Number, redraw:Function) {
            this.width = width;
            this.redraw = redraw;
        }

        public function rows(tab:String, s:Object):Sprite {
            var rows:Sprite = new Sprite();
            // In a browser (web/page) the renderer is the browser's, and the sizes are the game's in its page.
            var web:Boolean = s.web;
            if (tab == "graphics") {
                var n:int = web ? 0 : 1;
                if (!web) row(rows, 0, "Renderer (restart)", segments(RENDERERS, s.renderer, 66, "renderer"));
                var on:Sprite = new Sprite();
                on.addChild(Pieces.text(s.active, 0, 8, 290, 15, 0xBFE6FF, "right"));
                row(rows, n++, "Running on", on);
                row(rows, n++, "Edge smoothing", segments([["low", "Low"], ["medium", "Medium"], ["high", "High"], ["best", "Best"]], s.quality, 70, "quality"));
                row(rows, n++, "Sharp text", segments(ON_OFF, s.sharp_text, 74, "sharp_text"));
                row(rows, n++, "Extra smoothing (supersample)", segments([[0, "Off"], [15, "1.5x"], [20, "2x"]], s.supersample_scale, 60, "supersample_scale"));
                row(rows, n++, "Extra smoothing sharpness", segments([[3, "Lanczos-3"], [2, "Lanczos-2"], [1, "Tent"]], s.supersample_filter, 70, "supersample_filter"));
                row(rows, n++, "Drawing in background", segments([[0, "Full"], [12, "12 fps"], [5, "5 fps"]], s.background_fps, 74, "background_fps"));
                var off:Boolean = s.motion_fps == 0;
                row(rows, n++, "Smooth motion", segments([[0, "Off"], [48, "48 fps"], [60, "60 fps"], [1, "VSync"]], s.motion_fps, 70, "motion_fps"));
                row(rows, n++, "Longest glide", Level.slider(s.motion_hop, off, function (v:int):void { set("motion_hop", v); }, 50, " px"), !off);
                row(rows, n++, "Glide animation too", segments(ON_OFF, s.smooth_frames, 74, "smooth_frames"), !off);
                row(rows, n++, "Snowball motion", segments([[0, "Off"], [1, "Behind"], [2, "On time"]], s.snowball, 74, "snowball"), !off);
                row(rows, n++, "Puffle speed-up", segments([[0, "Off"], [3, "Half"], [1, "Light"], [2, "Smooth"]], s.puffle_ease, 62, "puffle_ease"), !off);
                row(rows, n++, "Puffle acceleration style", segments([[0, "In & out"], [1, "In"], [2, "Out"]], s.puffle_curve, 74, "puffle_curve"), !off);
                row(rows, n++, "Hide new arrivals", segments([[0, "Off"], [2, "2 frames"], [4, "4 frames"]], s.hide_new, 74, "hide_new"), !off);
                row(rows, n++, "No smoothing while dancing", segments(ON_OFF, s.still_dancers, 74, "still_dancers"), !off);
                note(rows, n++, "Smooth motion draws moving things between the game's 24 frames a second; the options under it need it. "
                    + "Dancing penguins' clothes and shadow can trail when smoothed. "
                    + "Extra smoothing costs about 2.3 (1.5x) or 4 (2x) times the GPU work.");
            } else if (tab == "sound") {
                level(rows, 0, "All sound", "master", s);
                level(rows, 1, "Music", "music", s);
                level(rows, 2, "Ambience", "ambience", s);
                level(rows, 3, "Effects", "effects", s);
                row(rows, 4, "Mute in background", segments(ON_OFF, s.background_mute, 74, "background_mute"));
            } else if (tab == "performance") {
                row(rows, 0, "Memory vs CPU", segments([[0, "Less CPU"], [1, "Balanced"], [2, "Less RAM"]], s.gc_mode, 92, "gc_mode"));
                row(rows, 1, "Pointer update rate", segments([[25, "25 / s"], [60, "60 / s"]], s.hover_hz, 74, "hover_hz"));
                note(rows, 2, "Less RAM costs a little more CPU. 60 updates a second turns your penguin to the pointer sooner; 25 spares CPU.");
                var p:int = 3;
                heading(rows, p++, "Advanced optimizations");
                note(rows, p++, "These may differ from Flash Player; switch one off if it misbehaves.");
                // Builds with the inexact feature: each switched on or off alone.
                var opts:Array = s.optimizations || [];
                for (var i:int = 0; i < opts.length; i++) {
                    row(rows, p + i, opts[i].label, segments(ON_OFF, opts[i].on, 74, "opt:" + opts[i].key));
                }
            } else {
                row(rows, 0, s.phone ? "Show stats" : "Show stats (F3)", segments([[0, "Off"], [1, "Basic"], [2, "Detailed"]], s.stats_level, 74, "stats_level"));
                var sizes:Array = [["small", "Small"], ["normal", "Normal"], ["large", "Large"], ["fullscreen", "Full"]];
                if (web) sizes.unshift(["fill", "Fill"]);
                row(rows, 1, s.phone ? "Show redraws" : "Show redraws (F4)", segments(ON_OFF, s.redraws, 74, "redraws"));
                var g:int = 2;
                if (!s.phone) row(rows, g++, web ? "Game size" : "Window size", segments(sizes, s.window_size, web ? 62 : 74, "window_size"));
                if (web) {
                    row(rows, g++, "Game position", segments([["top", "Top"], ["gap", "Lower"], ["centre", "Centre"]], s.game_place, 74, "game_place"));
                    row(rows, g++, "Space below the top bar", segments([["none", "None"], ["near", "Small"], ["far", "Large"]], s.bar_gap, 74, "bar_gap"));
                }
                if (s.phone) {
                    row(rows, g++, "Screen", segments([["sideways", "Sideways"], ["upright", "Upright"], ["auto", "Auto"]], s.orientation, 84, "orientation"));
                    row(rows, g++, "Keyboard", segments([[false, "When needed"], [true, "Always"]], s.keyboard_always, 112, "keyboard_always"));
                }
                if (!web) row(rows, g++, "Game bar", segments([[true, "Sides"], [false, "Bottom"]], s.side_bar, 84, "side_bar"));
                if (!web) row(rows, g++, "Bar ends", segments([[true, "Rounded"], [false, "Open"]], s.side_bar_ends, 84, "side_bar_ends"));
                row(rows, g++, "Side color", segments([["blue", "Blue"], ["navy", "Navy"], ["grey", "Grey"], ["black", "Black"]], s.sides, 66, "sides"));
                row(rows, g++, "Border and corners", segments([[true, "Show"], [false, "Hide"]], s.game_border, 74, "game_border"));
                if (s.release) row(rows, g++, "Look for updates at start", segments(ON_OFF, s.check_updates, 74, "check_updates"));
                if (!s.phone) note(rows, g++, "Small is 712 x 450 (0.75x), Normal 950 x 600, Large 1425 x 900 (1.5x). "
                    + (web ? "Fill is the browser's window, Full the whole screen (F11, Esc goes back)." : "Full is the whole screen (also F11)."));
                // The browser keeps the web version's files itself.
                if (!web) {
                    // The browser chooses the web version's addresses itself.
                    row(rows, g++, "Connect over", segments([["auto", "Auto"], ["ipv4", "IPv4"], ["ipv6", "IPv6"]], s.network, 74, "network"));
                    note(rows, g++, "Auto uses whichever answers first. Pick IPv4 if connections time out on a network whose IPv6 is broken.");
                    row(rows, g++, "Downloaded game files", cache(s.cache_size));
                    note(rows, g++, "Clear them if a server's update shows wrong or old pictures; the game downloads what it needs again.");
                }
                heading(rows, g++, "Skip parts of the game (applies on next server load)");
                row(rows, g++, "Skip new-player intro", segments(ON_OFF, s.skip_intro, 74, "skip_intro"));
                row(rows, g++, "Skip puffle & mine HUDs", segments(ON_OFF, s.skip_huds, 74, "skip_huds"));
                row(rows, g++, "Skip stamps & chat suggestions", segments(ON_OFF, s.skip_extras, 74, "skip_extras"));
                note(rows, g++, "Skipping saves memory (about 100, 70 and 13 MB) but takes the tour and quests, puffle tricks, "
                    + "the mine's coin count, the stamp book and phrase suggestions with it.");
            }
            return rows;
        }

        // A level slider with its own mute pill.
        private function level(rows:Sprite, index:int, label:String, key:String, s:Object):void {
            var muted:Boolean = s[key + "_mute"];
            var c:Sprite = new Sprite();
            c.addChild(Level.slider(s[key], muted, function (v:int):void { set(key, v); }));
            var mute:Sprite = Pieces.pill(muted ? "Muted" : "Mute", 78, 34, muted ? "selected" : "button", function ():void {
                set(key + "_mute", !muted);
            });
            mute.x = 186;
            c.addChild(mute);
            row(rows, index, label, c);
        }

        // The saved files' size and a Clear pill (glacier_clear_cache), then the size again.
        private function cache(bytes:Number):Sprite {
            var c:Sprite = new Sprite();
            var mb:Number = Math.round((bytes || 0) / 1048576);
            c.addChild(Pieces.text(mb + " MB", 0, 8, 110, 15, 0xBFE6FF, "right"));
            var clear:Sprite = Pieces.pill("Clear", 78, 34, mb > 0 ? "button" : "selected", function ():void {
                ExternalInterface.call("glacier_clear_cache");
                redraw();
            });
            clear.x = 118;
            c.addChild(clear);
            return c;
        }

        // A label on the left and its control right-aligned.
        // A greyed-out row (`enabled` false) takes no clicks.
        private function row(rows:Sprite, index:int, label:String, control:Sprite, enabled:Boolean = true):void {
            var y:Number = index * ROW;
            var t:TextField = Pieces.text(label, 8, 0, width - control.width - 16, 15);
            t.y = y + (34 - t.height) / 2 + 2;
            rows.addChild(t);
            control.x = width - control.width;
            control.y = y + 2;
            rows.addChild(control);
            if (!enabled) {
                t.alpha = control.alpha = 0.4;
                control.mouseChildren = control.mouseEnabled = false;
            }
        }

        private function heading(rows:Sprite, index:int, text:String):void {
            rows.addChild(Pieces.text(text, 8, index * ROW + 14, width - 16, 15, 0xFFFFFF, "left", Pieces.TEXT_FONT, true));
        }

        private function note(rows:Sprite, index:int, text:String):void {
            var t:TextField = Pieces.text(text, 8, index * ROW + 6, width - 16, 13, 0xBFE6FF);
            t.multiline = true;
            t.wordWrap = true;
            t.height = t.textHeight + 6;
            rows.addChild(t);
        }

        // Pills side by side, the current value's one selected; a click saves that value.
        private function segments(options:Array, current:*, pillWidth:Number, key:String):Sprite {
            var s:Sprite = new Sprite();
            for (var i:int = 0; i < options.length; i++) {
                var value:* = options[i][0];
                var p:Sprite = Pieces.pill(options[i][1], pillWidth, 34, value == current ? "selected" : "button", choose(set, key, value));
                p.x = i * (pillWidth + 4);
                s.addChild(p);
            }
            return s;
        }

        private function set(key:String, value:*):void {
            ExternalInterface.call("glacier_set", key, value);
            redraw();
        }

        private static function choose(f:Function, key:String, value:*):Function {
            return function ():void { f(key, value); };
        }
    }
}
