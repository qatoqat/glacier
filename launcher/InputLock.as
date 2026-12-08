package {
    import flash.display.Graphics;
    import flash.display.Sprite;
    import flash.events.MouseEvent;
    import flash.external.ExternalInterface;
    import flash.geom.Rectangle;

    // While glacier is driven through its control socket, a padlock (top right, or beside the
    // client's bottom bar in a room) shows
    // whether the desktop's own input is kept from the movie (closed: locked, open: unlocked); a
    // click asks glacier to toggle. glacier does the keeping, all of it while locked, and takes
    // a click on the padlock's area itself to unlock (this reports the area: glacier_lock_area,
    // stage pixels).
    public class InputLock {
        // Inset from the stage's corner: twice the gap the client's outer blue border leaves.
        private static const SIZE:Number = 24, INSET:Number = 7;
        // In a room, beside the client's bottom bar instead (its right end and its buttons'
        // middle, stage pixels), with about the corner's visible gap, clear of windows' close
        // buttons at the top right.
        private static const BAR_RIGHT:Number = 664, BAR_BUTTONS_Y:Number = 460, BAR_GAP:Number = 3;

        private var state:String = "off";
        private var hud:Boolean;
        private var area:Rectangle = new Rectangle(0, 0, 760, 480);

        private var lock:Sprite = new Sprite();

        public function InputLock(parent:Sprite) {
            lock.buttonMode = true;
            lock.addEventListener(MouseEvent.CLICK, function (e:MouseEvent):void {
                ExternalInterface.call("glacier_lock_toggle");
            });
            lock.visible = false;
            parent.addChild(lock);
        }

        public function get parts():Array {
            return [lock];
        }

        // "off" (no control socket), "locked" or "unlocked"; `stage` is the movie's area.
        public function show(newState:String, stage:Rectangle):void {
            state = newState;
            area = stage;
            place();
        }

        // Whether the client's HUD (its bottom bar) is up.
        public function setHud(shown:Boolean):void {
            hud = shown;
            if (state != "off") place();
        }

        private function place():void {
            lock.visible = state != "off";
            drawLock(state == "locked");
            lock.x = hud ? BAR_RIGHT + BAR_GAP : area.right - SIZE - INSET;
            lock.y = hud ? BAR_BUTTONS_Y - SIZE / 2 : area.y + INSET;
            var bounds:Rectangle = lock.stage ? lock.getBounds(lock.stage) : new Rectangle(lock.x, lock.y, SIZE, SIZE);
            ExternalInterface.call("glacier_lock_area", bounds.x, bounds.y, bounds.width, bounds.height);
        }

        private function drawLock(locked:Boolean):void {
            var g:Graphics = lock.graphics;
            const R:Number = SIZE / 2;
            g.clear();
            for each (var ring:Array in [[R, Pieces.EDGE], [R - 2, Pieces.RIM], [R - 4, locked ? Pieces.SELECTED : Pieces.BUTTON]]) {
                g.beginFill(ring[1]);
                g.drawCircle(R, R, ring[0]);
            }
            g.endFill();
            // The body, and the shackle: closed over it, or lifted open. Open, the whole lock sits
            // lower so its lifted shackle stays inside the button.
            var low:Number = locked ? 0 : 2;
            var lift:Number = locked ? 0 : 3;
            g.beginFill(0xFFFFFF);
            g.drawRoundRect(R - 5, R - 1 + low, 10, 7, 3);
            g.endFill();
            g.lineStyle(2, 0xFFFFFF);
            g.moveTo(R - 3, R - 1 + low - lift);
            g.curveTo(R - 3, R - 7 + low - lift, R, R - 7 + low - lift);
            g.curveTo(R + 3, R - 7 + low - lift, R + 3, R - 1 + low - lift);
            g.lineStyle();
            lock.alpha = locked ? 1 : 0.7;
        }
    }
}
