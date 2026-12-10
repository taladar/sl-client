// probe: events/os-teleport-far
// script: Mover
// order: 2
// drive: none
// library: opensim
//
// The object osTeleportObject moves (see the Relay): prim A, linked to prim
// B as its root. It answers "who" from channel -7393 with its key and, told
// "link <key>", asks its owner for PERMISSION_CHANGE_LINKS and links that
// prim to itself. Told "leg <how>", it waits a second and calls
// osTeleportObject on itself to the point a whole number of regions away
// that the leg names, at its own place in that region and three metres up:
// `far`, two regions west, a region that touches neither this one nor its
// neighbours; `diagonal`, one region north-east, which touches this one at
// a corner only; `beyond`, five regions west, where no region is. Once it is
// in another region it waits three seconds, notes where it is, and calls
// osTeleportObject on itself back to where it stood before the leg, then
// waits three more at home and says what it heard: every `changed`,
// `on_rez` and start of its script with the region it was in (`home` or
// `away`), and how the leg went: what the call there and the call back
// returned (-9 where a call was not made), how many regions east and north
// of home it arrived in, and how far across from its own place in that
// region it stood there, in whole metres (-1 where it did not arrive). A
// region's say does not cross a border, so it keeps all that until it is
// home. Its description keeps the region it began in, that region's corner,
// the point it left from and the region it arrived in, so a script that
// starts again in the other region still goes home and reports, as the leg
// `reset`, with where it went. Told "die", it deletes its object.
integer TO = -7393;
integer FROM = -7394;

key child;
string home;
// The global corner of the region it began in.
vector corner;
// Where it stood before the leg's call, in the region it began in.
vector start;
// Set when the link is made: a script that starts again loses it.
integer armed;
string how = "";
// 1 settling, 2 teleporting, 3 away, 4 coming back, 5 home.
integer step;
float waited;
integer crossed;
integer result = -9;
integer back_result = -9;
// The regions east and north of home it arrived in, and how far across from
// its own place there it stood.
integer east;
integer north;
integer drift = -1;
integer back;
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

// The regions east and north of home the leg `name` goes.
vector steps(string name)
{
    if (name == "far")
    {
        return <-2.0, 0.0, 0.0>;
    }
    if (name == "diagonal")
    {
        return <1.0, 1.0, 0.0>;
    }
    return <-5.0, 0.0, 0.0>;
}

// Keeps in the description what a script that starts again needs: the
// region it began in, its corner, the point it left from, the starts in the
// other region not yet said, and the regions east and north of home it
// arrived in.
keep(integer earlier)
{
    llSetObjectDesc("probe-ran|" + home + "|" + (string)corner + "|" + (string)start + "|"
        + (string)earlier + "|" + (string)east + "|" + (string)north);
}

// osTeleportObject of itself back to where it stood before the leg.
integer go_home()
{
    vector here = llGetRegionCorner();
    return osTeleportObject(llGetKey(), start + corner - here, ZERO_ROTATION, 0);
}

report()
{
    llSetTimerEvent(0.0);
    keep(0);
    integer i;
    for (i = 0; i < llGetListLength(heard); ++i)
    {
        llRegionSay(FROM, "ev A " + how + " " + llList2String(heard, i));
    }
    llRegionSay(FROM, "done A " + how + " crossed=" + (string)crossed + " result="
        + (string)result + " east=" + (string)east + " north=" + (string)north + " drift="
        + (string)drift + " home=" + (string)back_result
        + " back=" + (string)back + " armed=" + (string)armed + " where=" + where());
}

// Notes the region it arrived in, and how far across from its own place
// there it stands.
arrived()
{
    vector here = llGetRegionCorner() - corner;
    east = llRound(here.x / 256.0);
    north = llRound(here.y / 256.0);
    vector p = llGetPos();
    drift = llRound(llVecDist(<p.x, p.y, 0.0>, <start.x, start.y, 0.0>));
}

default
{
    state_entry()
    {
        home = llGetRegionName();
        corner = llGetRegionCorner();
        llListen(TO, "", NULL_KEY, "");
        list kept = llParseStringKeepNulls(llGetObjectDesc(), ["|"], []);
        if (llList2String(kept, 0) != "probe-ran")
        {
            start = llGetPos();
            keep(0);
            return;
        }
        // Started again: the region it began in, its corner, the point it
        // left from and where it arrived are what its description kept.
        home = llList2String(kept, 1);
        corner = (vector)llList2String(kept, 2);
        start = (vector)llList2String(kept, 3);
        east = llList2Integer(kept, 5);
        north = llList2Integer(kept, 6);
        // The starts in the other region not yet said, which a start at home
        // wipes the list of.
        integer earlier = llList2Integer(kept, 4);
        if (where() == "away")
        {
            arrived();
            keep(earlier + 1);
        }
        else
        {
            integer i;
            for (i = 0; i < earlier; ++i)
            {
                heard += ["reset 0 away"];
            }
            keep(0);
        }
        note("reset", 0);
        if (where() == "home")
        {
            llRegionSay(FROM, "hello A home");
            if (earlier)
            {
                // Started again on coming home, the leg it was on lost: it
                // says what it has, the region it arrived in included.
                how = "reset";
                crossed = 1;
                back = 1;
                report();
            }
            return;
        }
        // In the other region: it goes home and says what it heard there.
        how = "reset";
        crossed = 1;
        back_result = go_home();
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
            back_result = -9;
            east = 0;
            north = 0;
            drift = -1;
            back = 0;
            start = llGetPos();
            keep(0);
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
            vector to = start + steps(how) * 256.0;
            to.z = start.z + 3.0;
            result = osTeleportObject(llGetKey(), to, ZERO_ROTATION, 0);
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
            arrived();
            back_result = go_home();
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
