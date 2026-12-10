// probe: events/os-teleport-crossing
// script: Mover
// order: 2
// drive: none
// library: opensim
//
// The object osTeleportObject moves (see the Relay): prim A, linked to prim
// B as its root. It answers "who" from channel -7393 with its key and, told
// "link <key>", asks its owner for PERMISSION_CHANGE_LINKS and links that
// prim to itself. Told "leg <how>", it picks the nearest edge of the region
// with a neighbour beyond it (once, and says which), goes four metres inside
// it with llSetRegionPos and a second later moves one of five ways:
// `inside`, osTeleportObject of itself to six metres inside the edge and at
// once again to five, both within the region; `self`, osTeleportObject of
// itself to two metres past the edge; `again`, the same a few seconds after
// `self` came home, within the 20 s OpenSim's code names for a second
// crossing by one mover; `other`, the Relay's osTeleportObject of it there
// (it tells the Relay the point); `void`, osTeleportObject of itself to two
// metres past the nearest edge with no neighbour, from four metres inside
// that one. Once it is in the other region it waits three seconds, steps
// back with llSetPos and waits three more at home, then says what it heard:
// every `changed`, `on_rez` and start of its script with the region it was in
// (`home` or `away`), and how the leg went: what each call returned, how far
// inside the leg's edge it stands, in whole metres, how many seconds lay
// between this call and its last (-1 where it does not know), and the last
// of the Relay's beats it heard before it left. A region's say
// does not cross a border, so it keeps all that until it is home. Its
// description keeps the region it began in and the edge, so a script that
// starts again over the border still steps home and reports, as the leg
// `reset`. Told "die", it deletes its object.
integer TO = -7393;
integer FROM = -7394;

key child;
string home;
// The edge it crosses, as a unit vector, and its name; "" until chosen.
vector dir;
string edge = "";
// The nearest edge with no neighbour, for the `void` leg; "" until chosen.
vector vdir;
string vedge = "";
// Set when the link is made: a script that starts again loses it.
integer armed;
string how = "";
// 1 settling inside the edge, 2 crossing, 3 away, 4 coming back, 5 home.
integer step;
float waited;
integer crossed;
integer result = -9;
integer second = -9;
integer since = -1;
// The last of the Relay's beats heard on the `other` leg; -1 for none.
integer beat = -1;
// When it last called osTeleportObject on itself, in Unix seconds; 0 before.
integer called;
integer back;
float height;
list heard;

string where()
{
    if (llGetRegionName() == home)
    {
        return "home";
    }
    return "away";
}

// OpenSim's own position bit (32768), which a move raises in each prim as it
// goes (events/changed-edits), is left out, and a `changed` of nothing else
// with it.
note(string kind, integer bits)
{
    if (kind == "changed")
    {
        bits = bits & ~0x8000;
        if (!bits)
        {
            return;
        }
    }
    heard += [kind + " " + (string)bits + " " + where()];
}

// The point `d` metres inside the edge `e` (past it, when negative), level
// with the prim, at the leg's height.
vector at(vector e, float d)
{
    vector p = llGetPos();
    p.z = height;
    if (e.x > 0.5)
    {
        p.x = 256.0 - d;
    }
    else if (e.x < -0.5)
    {
        p.x = d;
    }
    else if (e.y > 0.5)
    {
        p.y = 256.0 - d;
    }
    else
    {
        p.y = d;
    }
    return p;
}

// How far inside the edge `e` it stands, read in the region it is now in.
float inside(vector e)
{
    vector p = llGetPos();
    if (e.x > 0.5)
    {
        return 256.0 - p.x;
    }
    if (e.x < -0.5)
    {
        return p.x;
    }
    if (e.y > 0.5)
    {
        return 256.0 - p.y;
    }
    return p.y;
}

// How far past the crossing edge it has come, read in the region it is now
// in.
float past()
{
    return 256.0 - inside(dir);
}

// The edge the leg is about.
vector leg_edge()
{
    if (how == "void")
    {
        return vdir;
    }
    return dir;
}

// Picks the nearest edge with a neighbour beyond it, and the nearest with
// none.
choose()
{
    vector p = llGetPos();
    list dirs = [<1.0, 0.0, 0.0>, <0.0, 1.0, 0.0>, <-1.0, 0.0, 0.0>, <0.0, -1.0, 0.0>];
    list names = ["east", "north", "west", "south"];
    list gaps = [256.0 - p.x, 256.0 - p.y, p.x, p.y];
    float best = 1000.0;
    float vbest = 1000.0;
    integer i;
    for (i = 0; i < 4; ++i)
    {
        vector d = llList2Vector(dirs, i);
        float gap = llList2Float(gaps, i);
        if (!llEdgeOfWorld(p, d))
        {
            if (gap < best)
            {
                best = gap;
                dir = d;
                edge = llList2String(names, i);
            }
        }
        else if (gap < vbest)
        {
            vbest = gap;
            vdir = d;
            vedge = llList2String(names, i);
        }
    }
    if (edge == "")
    {
        edge = "none";
    }
    if (vedge == "")
    {
        vedge = "none";
    }
    llSetObjectDesc("probe-ran|" + home + "|" + edge);
    llRegionSay(FROM, "edge A " + edge + " " + vedge);
}

// The unit vector of the edge `name`.
vector toward(string name)
{
    if (name == "east")
    {
        return <1.0, 0.0, 0.0>;
    }
    if (name == "north")
    {
        return <0.0, 1.0, 0.0>;
    }
    if (name == "west")
    {
        return <-1.0, 0.0, 0.0>;
    }
    return <0.0, -1.0, 0.0>;
}

// osTeleportObject of itself to `to`, noting how long since its last.
integer teleport(vector to)
{
    integer now = llGetUnixTime();
    if (called)
    {
        since = now - called;
    }
    called = now;
    return osTeleportObject(llGetKey(), to, ZERO_ROTATION, 0);
}

report()
{
    llSetTimerEvent(0.0);
    llSetObjectDesc("probe-ran|" + home + "|" + edge + "|0");
    integer i;
    for (i = 0; i < llGetListLength(heard); ++i)
    {
        llRegionSay(FROM, "ev A " + how + " " + llList2String(heard, i));
    }
    integer gap = -1;
    if (how != "reset")
    {
        gap = llRound(inside(leg_edge()));
    }
    llRegionSay(FROM, "done A " + how + " crossed=" + (string)crossed + " result="
        + (string)result + " second=" + (string)second + " inside=" + (string)gap
        + " since=" + (string)since + " beat=" + (string)beat + " back=" + (string)back + " armed=" + (string)armed
        + " where=" + where());
}

default
{
    state_entry()
    {
        home = llGetRegionName();
        vector start = llGetPos();
        height = start.z + 3.0;
        llListen(TO, "", NULL_KEY, "");
        list kept = llParseStringKeepNulls(llGetObjectDesc(), ["|"], []);
        if (llList2String(kept, 0) != "probe-ran")
        {
            llSetObjectDesc("probe-ran|" + home + "|");
            return;
        }
        // Started again: the region it began in, and the edge it crossed,
        // are what its description kept.
        home = llList2String(kept, 1);
        edge = llList2String(kept, 2);
        // The starts over the border not yet said, which a start at home
        // wipes the list of.
        integer earlier = llList2Integer(kept, 3);
        if (edge != "" && edge != "none")
        {
            dir = toward(edge);
        }
        if (where() == "away")
        {
            llSetObjectDesc("probe-ran|" + home + "|" + edge + "|" + (string)(earlier + 1));
        }
        else
        {
            integer i;
            for (i = 0; i < earlier; ++i)
            {
                heard += ["reset 0 away"];
            }
            llSetObjectDesc("probe-ran|" + home + "|" + edge + "|0");
        }
        note("reset", 0);
        if (where() == "home" || edge == "" || edge == "none")
        {
            llRegionSay(FROM, "hello A " + where());
            if (edge != "" && edge != "none")
            {
                // Started again on coming home, the leg it was on lost: it
                // says what it has.
                how = "reset";
                report();
            }
            return;
        }
        // Over the border: it steps home and says what it heard there.
        how = "reset";
        crossed = 1;
        llSetPos(llGetPos() - dir * (past() + 4.0));
        step = 4;
        waited = 0.0;
        llSetTimerEvent(0.25);
    }

    on_rez(integer param)
    {
        note("on_rez", param);
    }

    listen(integer channel, string name, key id, string message)
    {
        list words = llParseString2List(message, [" "], []);
        string kind = llList2String(words, 0);
        if (kind == "who")
        {
            llRegionSay(FROM, "key A " + (string)llGetKey());
        }
        else if (kind == "link")
        {
            child = llList2Key(words, 1);
            llRequestPermissions(llGetOwner(), PERMISSION_CHANGE_LINKS);
        }
        else if (kind == "leg")
        {
            how = llList2String(words, 1);
            heard = [];
            crossed = 0;
            result = -9;
            second = -9;
            since = -1;
            beat = -1;
            back = 0;
            if (edge == "")
            {
                choose();
            }
            if (edge == "none" || (how == "void" && vedge == "none"))
            {
                report();
                return;
            }
            llSetRegionPos(at(leg_edge(), 4.0));
            step = 1;
            waited = 0.0;
            llSetTimerEvent(0.25);
        }
        else if (kind == "result")
        {
            result = llList2Integer(words, 1);
        }
        else if (kind == "beat")
        {
            beat = llList2Integer(words, 1);
        }
        else if (kind == "die")
        {
            llDie();
        }
    }

    run_time_permissions(integer perms)
    {
        llRegionSay(FROM, "perms A " + (string)perms);
        if (perms & PERMISSION_CHANGE_LINKS)
        {
            llCreateLink(child, TRUE);
        }
    }

    changed(integer change)
    {
        note("changed", change);
        if (change & CHANGED_LINK)
        {
            armed = 1;
            llRegionSay(FROM, "linked A " + (string)change);
        }
    }

    timer()
    {
        waited += 0.25;
        if (step == 1)
        {
            if (waited < 1.0)
            {
                return;
            }
            step = 2;
            waited = 0.0;
            if (how == "inside")
            {
                result = teleport(at(dir, 6.0));
                second = teleport(at(dir, 5.0));
                report();
            }
            else if (how == "other")
            {
                vector to = at(dir, -2.0);
                llRegionSay(FROM, "near A " + (string)to);
            }
            else
            {
                result = teleport(at(leg_edge(), -2.0));
            }
            return;
        }
        if (step == 2)
        {
            if (where() == "away")
            {
                crossed = 1;
                step = 3;
                waited = 0.0;
                return;
            }
            if (waited >= 5.0)
            {
                report();
            }
            return;
        }
        if (step == 3)
        {
            if (waited < 3.0)
            {
                return;
            }
            llSetPos(llGetPos() - dir * (past() + 4.0));
            step = 4;
            waited = 0.0;
            return;
        }
        if (step == 4)
        {
            if (where() == "home")
            {
                back = 1;
                step = 5;
                waited = 0.0;
            }
            else if (waited >= 8.0)
            {
                report();
            }
            return;
        }
        if (waited >= 3.0)
        {
            report();
        }
    }
}
