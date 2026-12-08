package {
    import flash.display.DisplayObject;
    import flash.display.Loader;
    import flash.display.MovieClip;
    import flash.display.Sprite;
    import flash.events.Event;
    import flash.events.MouseEvent;
    import flash.external.ExternalInterface;
    import flash.filters.BitmapFilterQuality;
    import flash.filters.GlowFilter;
    import flash.geom.Rectangle;
    import flash.system.ApplicationDomain;
    import flash.system.LoaderContext;
    import flash.text.TextField;
    import flash.utils.ByteArray;

    // glacier's own UI, put on top of the stage by glacier (Player::load_stage_overlay) so it
    // scales with the game. In a game its window frame and close button are the client's own,
    // from the prompt library club_penguin.swf embeds; in the launcher they are drawn alike
    // (Frames). F12 calls glacier_toggle_settings, F2 glacier_toggle_menu, and the F3 stats
    // come through glacier_stats.
    public class Ui extends Sprite {
        private static const PROMPTS:String = "com.clubpenguin.main.view.EmbeddedAssets_PromptAssets_dataClass";
        private static const LOG_TABS:Array = [["all", "All"], ["error", "Errors"], ["warn", "Warnings"]];
        private static const W:Number = 520, H:Number = 380;
        // Scroll panels from x 26 to where their scrollbar, SCROLL_GAP beyond, ends level with
        // the close button's right edge (14 in from the frame's).
        private static const PANEL_W:Number = W - 14 - Slider.SIZE - Pieces.SCROLL_GAP - 26;

        private var prompt:Class;
        private var window:Sprite;
        private var windowKind:String;
        private var menuPage:String = "main";
        private var logFilter:String = "all";
        private var tab:String = "general";
        private var statsLine:TextField;
        /// Holds the stats: clicks go through to the game under it, and it turns half
        /// see-through while the pointer is over it.
        private var statsBox:Sprite;
        private var buddies:Buddies;
        private var hud:Boolean;
        private var settingsTabs:SettingsTabs = new SettingsTabs(PANEL_W - 24, redraw);
        /// The settings rows' scrolled view and its tab: a change redraws the window, which
        /// keeps the scroll position on the same tab.
        private var settingsView:Sprite;
        private var settingsViewTab:String;
        private var inputLock:InputLock;
        private var notices:Notice;

        public function Ui() {
            // This layer itself takes no clicks: a hit on a part that ignores the mouse (the
            // stats) would otherwise stop here instead of reaching the game under it. Windows
            // and the input lock are mouse-enabled sprites of their own.
            mouseEnabled = false;
            addEventListener(Event.ADDED_TO_STAGE, init);
        }

        private function init(e:Event):void {
            // The Loader glacier adds this layer with would take the clicks it passes on.
            if (parent is Loader) Loader(parent).mouseEnabled = false;
            stage.addEventListener(Event.ADDED, keepOnTop);
            notices = new Notice(this);
            inputLock = new InputLock(this);
            // Windows and panels open under the input lock and the stats.
            var ui:Ui = this;
            addEventListener(Event.ADDED, function (e:Event):void {
                if (e.target.parent != ui || inputLock.parts.indexOf(e.target) >= 0 || e.target == statsBox) return;
                for each (var part:Sprite in inputLock.parts) ui.addChild(part);
                if (statsBox) ui.addChild(statsBox);
            });
            buddies = new Buddies(this, function (onClose:Function):Sprite {
                return prompt ? framed(BuddyPanel.W, BuddyPanel.H, onClose) : null;
            });
            if (ExternalInterface.available) {
                var now:Object = ExternalInterface.call("glacier_settings");
                Slider.touch = now && now.touch;
                ExternalInterface.addCallback("glacier_toggle_settings", function ():void { toggle("settings"); });
                ExternalInterface.addCallback("glacier_toggle_menu", function ():void {
                    menuPage = "main";
                    toggle("menu");
                });
                ExternalInterface.addCallback("glacier_refresh", function ():void { if (windowKind == "settings") redraw(); });
                ExternalInterface.addCallback("glacier_stats", showStats);
                ExternalInterface.addCallback("glacier_buddies", function (show:Boolean):void { buddies.show(show); });
                ExternalInterface.addCallback("glacier_found", function (found:Object):void { buddies.found(found); });
                // Before glacier_roster, whose arrival tells glacier the panel is ready.
                ExternalInterface.addCallback("glacier_friend_images", function (pngs:Object):void {
                    FriendImages.load(pngs, buddies.refresh);
                });
                ExternalInterface.addCallback("glacier_roster", function (data:Object):void { buddies.update(data); });
                ExternalInterface.addCallback("glacier_notice", function (n:Object):void { notices.add(n); });
                ExternalInterface.addCallback("glacier_lock", function (state:String):void { inputLock.show(state, movieSize()); });
                ExternalInterface.addCallback("glacier_hud", function (shown:Boolean):void {
                    hud = shown;
                    inputLock.setHud(shown);
                    notices.setHud(shown);
                    if (statsLine) showStats(statsLine.text);
                });
            }
            var domain:ApplicationDomain = stage.getChildAt(0).loaderInfo.applicationDomain;
            if (!domain.hasDefinition(PROMPTS)) return;
            var loader:Loader = new Loader();
            loader.contentLoaderInfo.addEventListener(Event.COMPLETE, function (e:Event):void {
                prompt = loader.contentLoaderInfo.applicationDomain.getDefinition("prompt_assets_fla.Prompt_1") as Class;
            });
            loader.loadBytes(new (domain.getDefinition(PROMPTS) as Class)() as ByteArray, new LoaderContext(false, new ApplicationDomain()));
        }

        // The client adds its own layers to the stage later; stay above them.
        private function keepOnTop(e:Event):void {
            if (DisplayObject(e.target).parent == stage && parent && stage.getChildIndex(parent) != stage.numChildren - 1) {
                stage.setChildIndex(parent, stage.numChildren - 1);
            }
        }

        private function promptAt(label:String):MovieClip {
            var p:MovieClip = new prompt() as MovieClip;
            p.gotoAndStop(label);
            return p;
        }

        // The root movie's own size; a client still streaming in can't tell yet, and is 760×480.
        private function movieSize():Rectangle {
            try {
                var info:Object = stage.getChildAt(0).loaderInfo;
                return new Rectangle(0, 0, info.width, info.height);
            } catch (e:Error) {
            }
            return new Rectangle(0, 0, 760, 480);
        }

        // F3 stats, white outlined in dark grey like the client's name tags: centred beside the
        // news and mail buttons while the client's HUD is up (glacier_hud, from the client's
        // hudVisibilityChanged), in the corner otherwise. Nothing to show hides them.
        private function showStats(lines:String):void {
            if (!statsLine) {
                statsLine = Pieces.text("", 0, 0, 500, 12);
                statsLine.multiline = true;
                // A hard #333333 edge like the client's name tags, not a soft shadow.
                statsLine.filters = [new GlowFilter(0x333333, 1, 4, 4, 40, BitmapFilterQuality.LOW)];
                // A label that ignores the mouse still passes a click to its parent (this
                // layer), so the stats get a holder that takes none at all.
                statsBox = new Sprite();
                statsBox.mouseEnabled = false;
                statsBox.mouseChildren = false;
                statsBox.addChild(statsLine);
                addChild(statsBox);
                // It takes no mouse events, so the pointer is checked each frame.
                statsBox.addEventListener(Event.ENTER_FRAME, function (e:Event):void {
                    var over:Boolean = statsBox.visible && stage
                        && statsBox.getBounds(stage).contains(stage.mouseX, stage.mouseY);
                    statsBox.alpha = over ? 0.5 : 1;
                });
            }
            // In the corner, inset like the stage's own outer blue border (a 2px text gutter).
            statsLine.x = hud ? 113 : 13;
            statsLine.y = hud ? 13.6 : 13;
            statsLine.text = lines;
            statsLine.width = statsLine.textWidth + 8;
            statsLine.height = statsLine.textHeight + 6;
            statsLine.visible = lines.length > 0;
        }

        // Opens the "settings" (F12) or "menu" (F2) window, or closes it if it is the one up;
        // only one is up at a time.
        private function toggle(kind:String):void {
            var was:String = windowKind;
            close();
            if (was == kind) return;
            window = kind == "menu" ? menuWindow() : kind == "console" ? consoleWindow() : settingsWindow(ExternalInterface.call("glacier_settings"));
            windowKind = kind;
            addChild(window);
            // The stats stay above everything, these windows included.
            if (statsBox) addChild(statsBox);
        }

        private function close():void {
            if (window) removeChild(window);
            window = null;
            windowKind = null;
        }

        private function redraw():void {
            var kind:String = windowKind;
            close();
            toggle(kind);
        }

        // F2: switch server, console logs or settings; "Switch server" leads to a second page.
        private function menuWindow():Sprite {
            var choices:Array = menuPage == "switch"
                ? (prompt ? [["launcher", "Back to server selection"]] : []).concat([["window", "Open a new window"]])
                : [["switch", "Switch server"], ["console", "Open console logs"], ["settings", "Open settings"]];
            const MW:Number = 340, MH:Number = 84 + choices.length * 56;
            var w:Sprite = framed(MW, MH);
            w.addChild(Pieces.title(menuPage == "switch" ? "SWITCH SERVER" : "GLACIER MENU", MW));
            for (var i:int = 0; i < choices.length; i++) {
                var b:Sprite = Pieces.pill(choices[i][1], 260, 46, "button", choose(menuChoice, choices[i][0]));
                b.x = (MW - 260) / 2;
                b.y = 60 + i * 56;
                w.addChild(b);
            }
            w.addChild(Pieces.text("Version " + ExternalInterface.call("glacier_settings").version, MW - 216, MH - 26, 200, 9, 0xBFE6FF, "right"));
            return center(w, MW, MH);
        }

        private function menuChoice(choice:String):void {
            switch (choice) {
                case "switch":
                    menuPage = "switch";
                    return redraw();
                case "console":
                case "settings":
                    return toggle(choice);
                default:
                    close();
                    ExternalInterface.call("glacier_menu", choice);
            }
        }

        // Styled like the settings window: tab pills for all lines, errors or warnings, and the
        // newest lines in the dark scrolling panel (Console), kept current while it is up.
        private function consoleWindow():Sprite {
            var w:Sprite = framed(W, H);
            w.addChild(Pieces.title("GLACIER CONSOLE LOGS", W));
            tabs(w, LOG_TABS, logFilter, 132, function (f:String):void { logFilter = f; redraw(); });
            var log:TextField = Console.field(PANEL_W - 24);
            var content:Sprite = new Sprite();
            content.addChild(log);
            var panel:Sprite = Pieces.scrollPanel(content, PANEL_W, H - 110 - 24);
            panel.x = 26;
            panel.y = 110;
            w.addChild(panel);
            // Badges on the Errors and Warnings tabs' top right corners (tabs are 132 wide, 8 apart).
            var badges:Object = {
                error: Console.badge(w, 26 + 140 + 132 - 10, 58, 0xE0453A),
                warn: Console.badge(w, 26 + 280 + 132 - 10, 58, 0xF0901C)
            };
            Console.follow(w, log, panel, function ():Array { return ExternalInterface.call("glacier_logs", logFilter); }, logFilter == "all",
                function ():Object { return ExternalInterface.call("glacier_log_counts"); }, badges);
            return center(w, W, H);
        }

        // Tab pills under the title; `pick(name)` switches.
        private static function tabs(w:Sprite, list:Array, current:String, width:Number, pick:Function):void {
            for (var i:int = 0; i < list.length; i++) {
                var t:Sprite = Pieces.pill(list[i][1], width, 40, current == list[i][0] ? "selected" : "button", choose(pick, list[i][0]));
                t.x = 26 + i * (width + 8);
                t.y = 56;
                w.addChild(t);
            }
        }

        private function framed(width:Number, height:Number, onClose:Function = null):Sprite {
            onClose = onClose || close;
            return prompt ? Frames.prompt(promptAt, width, height, onClose) : Frames.drawn(width, height, onClose);
        }

        // Sized as in the client's 760×480 stage, whatever stage this is (the launcher's is larger).
        private function center(w:Sprite, width:Number, height:Number):Sprite {
            var movie:Rectangle = movieSize();
            w.scaleX = w.scaleY = movie.width / 760;
            w.x = Math.round((movie.width - width * w.scaleX) / 2);
            w.y = Math.round((movie.height - height * w.scaleY) / 2);
            return w;
        }

        // Laid out like the client's General Settings: title, tab pills, then the tab's rows
        // in the dark scrolling panel.
        private function settingsWindow(settings:Object):Sprite {
            var w:Sprite = framed(W, H);
            w.addChild(Pieces.title("GLACIER SETTINGS", W));
            tabs(w, SettingsTabs.LIST, tab, 112, function (n:String):void { tab = n; redraw(); });
            var keep:Number = settingsView && settingsViewTab == tab ? settingsView.scrollRect.y : 0;
            var rows:Sprite = settingsTabs.rows(tab, settings);
            var panel:Sprite = Pieces.scrollPanel(rows, PANEL_W, H - 110 - 24);
            settingsView = panel.getChildByName("view") as Sprite;
            settingsViewTab = tab;
            if (keep > 0) {
                var r:Rectangle = settingsView.scrollRect;
                r.y = keep;
                settingsView.scrollRect = r;
            }
            panel.x = 26;
            panel.y = 110;
            w.addChild(panel);
            return center(w, W, H);
        }

        private static function choose(f:Function, value:*):Function {
            return function ():void { f(value); };
        }
    }
}
