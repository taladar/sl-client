// probe: events/changed-crossing
// script: Mover
// order: 2
// drive: none
//
// The object that crosses (see the Relay): prim A, linked to prim B as its
// root. It answers "who" from channel -7391 with its key and, told
// "link <key>", asks its owner for PERMISSION_CHANGE_LINKS and links that
// prim to itself. Told "leg <how>", it picks the nearest edge of the region
// with a neighbour beyond it (once, and says which), goes four metres inside
// it with llSetRegionPos (seven for a push) and crosses it one of four ways:
// `setpos`, an llSetPos two metres past the edge; `regionpos`, an
// llSetRegionPos there; `edit`, the owner's viewer moving it six metres on
// (it asks the Relay to have it done); `push`, turned physical and floated
// over at four metres a second. Once it is in the other region it waits five
// seconds, steps back with llSetPos and waits five more at home, then says
// what it heard: every `changed`, `on_rez` and start of its script with the
// region it was in (`home` or `away`), and how the leg went. A region's say
// does not cross a border, so it keeps all that until it is home. Its
// description keeps the region it began in and the edge, so a script that
// starts again over the border still steps home and reports, as the leg
// `reset`. Told "die", it deletes its object.
integer TO = -7391;
integer FROM = -7392;

key child;
string home;
// The edge it crosses, as a unit vector, and its name; "" until chosen.
vector dir;
string edge = "";
// Set when the link is made: a script that starts again loses it.
integer armed;
string how = "";
// 1 settling inside the edge, 2 crossing, 3 away, 4 coming back, 5 home.
integer step;
float waited;
integer crossed;
integer result = -1;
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

// The point `d` metres inside the chosen edge (past it, when negative), level
// with the prim, at the leg's height.
vector at_edge(float d)
{
    vector p = llGetPos();
    p.z = height;
    if (dir.x > 0.5)
    {
        p.x = 256.0 - d;
    }
    else if (dir.x < -0.5)
    {
        p.x = d;
    }
    else if (dir.y > 0.5)
    {
        p.y = 256.0 - d;
    }
    else
    {
        p.y = d;
    }
    return p;
}

// How far past the edge it has come, read in the region it is now in.
float past()
{
    vector p = llGetPos();
    if (dir.x > 0.5)
    {
        return p.x;
    }
    if (dir.x < -0.5)
    {
        return 256.0 - p.x;
    }
    if (dir.y > 0.5)
    {
        return p.y;
    }
    return 256.0 - p.y;
}

// Picks the nearest edge with a neighbour beyond it.
choose()
{
    vector p = llGetPos();
    list dirs = [<1.0, 0.0, 0.0>, <0.0, 1.0, 0.0>, <-1.0, 0.0, 0.0>, <0.0, -1.0, 0.0>];
    list names = ["east", "north", "west", "south"];
    list gaps = [256.0 - p.x, 256.0 - p.y, p.x, p.y];
    float best = 1000.0;
    integer i;
    for (i = 0; i < 4; ++i)
    {
        vector d = llList2Vector(dirs, i);
        float gap = llList2Float(gaps, i);
        if (!llEdgeOfWorld(p, d) && gap < best)
        {
            best = gap;
            dir = d;
            edge = llList2String(names, i);
        }
    }
    if (edge == "")
    {
        edge = "none";
    }
    llSetObjectDesc("probe-ran|" + home + "|" + edge);
    llRegionSay(FROM, "edge A " + edge);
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

stop_push()
{
    if (how == "push")
    {
        llSetVelocity(ZERO_VECTOR, FALSE);
        llSetStatus(STATUS_PHYSICS, FALSE);
    }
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
    llRegionSay(FROM, "done A " + how + " crossed=" + (string)crossed + " result="
        + (string)result + " back=" + (string)back + " armed=" + (string)armed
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
            result = -1;
            back = 0;
            if (edge == "")
            {
                choose();
            }
            if (edge == "none")
            {
                report();
                return;
            }
            float inside = 4.0;
            if (how == "push")
            {
                inside = 7.0;
            }
            llSetRegionPos(at_edge(inside));
            step = 1;
            waited = 0.0;
            llSetTimerEvent(0.25);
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
            if (how == "setpos")
            {
                llSetPos(at_edge(-2.0));
            }
            else if (how == "regionpos")
            {
                result = llSetRegionPos(at_edge(-2.0));
            }
            else if (how == "edit")
            {
                llRegionSay(FROM, "near A " + edge);
            }
            else
            {
                llSetBuoyancy(1.0);
                llSetStatus(STATUS_PHYSICS, TRUE);
                llSetVelocity(dir * 4.0, FALSE);
            }
            return;
        }
        if (step == 2)
        {
            if (where() == "away")
            {
                stop_push();
                crossed = 1;
                step = 3;
                waited = 0.0;
                return;
            }
            float limit = 3.0;
            if (how == "edit")
            {
                limit = 15.0;
            }
            else if (how == "push")
            {
                limit = 8.0;
                llSetVelocity(dir * 4.0, FALSE);
            }
            if (waited >= limit)
            {
                stop_push();
                report();
            }
            return;
        }
        if (step == 3)
        {
            if (waited < 5.0)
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
        if (waited >= 5.0)
        {
            report();
        }
    }
}
