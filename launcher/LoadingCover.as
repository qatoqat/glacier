package {
    import flash.display.Loader;
    import flash.display.Sprite;
    import flash.display.StageAlign;
    import flash.display.StageScaleMode;
    import flash.events.Event;
    import flash.events.IOErrorEvent;
    import flash.external.ExternalInterface;
    import flash.net.URLRequest;
    import flash.system.ApplicationDomain;
    import flash.system.LoaderContext;
    import flash.text.TextField;
    import flash.utils.setTimeout;

    // What the launcher shows while a server loads: the server's own loading screen (Club
    // Penguin's spinner and progress bar) where the client will draw it, until the host replaces
    // the launcher. The host sends the screen through glacier_loader (a cached copy of the
    // client with its document class unlinked) and the progress through glacier_progress (0..1).
    public class LoadingCover {
        private static const GAME_W:int = 760;
        private static const GAME_H:int = 480;
        private static const LOADING_SCREEN:String = "com.clubpenguin.main.view.ui.LoadingScreenView";

        public static function show(host:Sprite, label:String, text:Function):void {
            var stage:Object = host.stage;
            stage.scaleMode = StageScaleMode.NO_SCALE;
            stage.align = StageAlign.TOP_LEFT;
            var cover:Sprite = new Sprite();
            var screen:Sprite = new Sprite();
            Launcher.drawBackground(screen.graphics, GAME_W / 950);
            var note:TextField = text("Connecting to " + label, 15, 0xBFE6FF, 0, GAME_H / 2 - 12, GAME_W, "center");
            // Only while the server's loader is missing (first connect) or slow to appear.
            note.visible = false;
            setTimeout(function ():void { note.visible = bar == null; }, 600);
            screen.addChild(note);
            cover.addChild(screen);
            host.addChild(cover);

            // The client's letterboxed, centred 760x480 stage, in window pixels.
            var layout:Function = function (e:Event = null):void {
                var sw:Number = stage.stageWidth, sh:Number = stage.stageHeight;
                var scale:Number = Math.min(sw / GAME_W, sh / GAME_H);
                screen.scaleX = screen.scaleY = scale;
                screen.x = (sw - GAME_W * scale) / 2;
                screen.y = (sh - GAME_H * scale) / 2;
            };
            layout();
            stage.addEventListener(Event.RESIZE, layout);

            var progress:Number = 0;
            var bar:Object = null;
            if (ExternalInterface.available) {
                ExternalInterface.addCallback("glacier_progress", function (fraction:Number):void {
                    progress = Math.max(0, Math.min(1, fraction));
                    if (bar) bar.progressBar.scaleX = progress;
                });
                ExternalInterface.addCallback("glacier_loader", function (url:String):void {
                    var loader:Loader = new Loader();
                    loader.contentLoaderInfo.addEventListener(Event.COMPLETE, function (e:Event):void {
                        try {
                            var view:Object = new (loader.contentLoaderInfo.applicationDomain.getDefinition(LOADING_SCREEN) as Class)();
                            view.loadingText.visible = false;
                            view.loadingBar.spinner.gotoAndPlay(1);
                            view.loadingBar.progressBar.scaleX = progress;
                            bar = view.loadingBar;
                            note.visible = false;
                            screen.addChild(view as Sprite);
                        } catch (error:Error) {
                            // Another client build without Club Penguin's loader: keep the note.
                        }
                    });
                    loader.contentLoaderInfo.addEventListener(IOErrorEvent.IO_ERROR, function (e:IOErrorEvent):void {});
                    loader.load(new URLRequest(url), new LoaderContext(false, new ApplicationDomain()));
                });
            }
        }
    }
}
