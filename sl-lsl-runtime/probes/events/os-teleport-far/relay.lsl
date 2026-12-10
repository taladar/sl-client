// probe: events/os-teleport-far
// script: Relay
// prim: C
// order: 3
// distance: 4
// drive: answer
// deadline: 180
//
// What osTeleportObject answers for a point in a region that does not touch
// the object's, or touches it only at a corner, whether the object goes there,
// and what its scripts hear. Prims A and B hold the Mover and the Child (see
// there); this prim, four metres east of prim A, stays where it is and prints
// what they say on channel -7394. Once it has both keys it asks for
// PERMISSION_CHANGE_LINKS to be granted and has the Mover link prim B to prim
// A. Then it runs three legs in turn, `far` (two regions west), `diagonal`
// (one north-east) and `beyond` (five west): it tells both to begin one,
// waits for the Mover to come home and say what it heard, then has the Child
// say what it heard. Each `changed` is printed with the leg and the region it
// came in (`home`, or `away` in the other region), without OpenSim's position
// bit (32768), which events/changed-edits measures; a script that starts
// again prints `reset`. The `leg` record says whether the object left, what
// the Mover's call there and its call back returned (-9 where a call was not
// made), how many regions east and north of home it arrived in and how far
// across from its own place there it stood, whether it came back, and
// whether the Mover still holds what it learnt at the link. Which of those
// regions a grid has is its own layout: the local OpenSim has a region two
// west and one north-east of Default Region and none five west, the fake
// grid one two west alone. On Second Life the Mover does not compile, and the
// compile error is the measurement.
string ID = "events/os-teleport-far";
integer TO = -7393;
integer FROM = -7394;

key owner;
key a;
key b;
// Which keys have come: 1 prim A's, 2 prim B's (an unset key is "", not
// NULL_KEY).
integer found;
// 0 finding the prims, 1 linking, 2 waiting for the Mover, 3 waiting for the
// Child, 4 between legs, 5 done.
integer phase;
integer ticks;
list LEGS = ["far", "diagonal", "beyond"];
integer leg = -1;

string q(string s)
{
    s = llDumpList2String(llParseStringKeepNulls(s, ["\\"], []), "\\\\");
    s = llDumpList2String(llParseStringKeepNulls(s, ["\""], []), "\\\"");
    s = llDumpList2String(llParseStringKeepNulls(s, ["\n"], []), "\\n");
    return "\"" + s + "\"";
}

emit(string rec, string fields)
{
    llOwnerSay("PROBE " + ID + " rec=" + rec + fields);
}

begin()
{
    emit("start", " region=" + q(llGetRegionName())
        + " channel=" + q(llGetEnv("sim_channel"))
        + " version=" + q(llGetEnv("sim_version")));
}

string names(integer bits)
{
    list NAMES = ["INVENTORY", "COLOR", "SHAPE", "SCALE", "TEXTURE", "LINK", "ALLOWED_DROP",
        "OWNER", "REGION", "TELEPORT", "REGION_START", "MEDIA", "RENDER_MATERIAL"];
    string out = "";
    integer i;
    for (i = 0; i < 13; ++i)
    {
        if (bits & (1 << i))
        {
            if (out != "")
            {
                out += "|";
            }
            out += llList2String(NAMES, i);
        }
    }
    integer rest = bits & ~0x1FFF;
    if (rest)
    {
        if (out != "")
        {
            out += "|";
        }
        out += (string)rest;
    }
    if (out == "")
    {
        out = "none";
    }
    return out;
}

string how()
{
    if (leg < 0)
    {
        return "link";
    }
    return llList2String(LEGS, leg);
}

// Begins the next leg, or ends the probe after the last.
next()
{
    ++leg;
    ticks = 0;
    if (leg >= llGetListLength(LEGS))
    {
        phase = 5;
        llRegionSay(TO, "die");
        return;
    }
    phase = 2;
    llRegionSay(TO, "leg " + how());
}

// The fields after the first three words of `words`, as a record's.
string rest(list words)
{
    string out = "";
    integer i;
    for (i = 3; i < llGetListLength(words); ++i)
    {
        out += " " + llList2String(words, i);
    }
    return out;
}

default
{
    state_entry()
    {
        begin();
        owner = llGetOwner();
        llListen(FROM, "", NULL_KEY, "");
        llRegionSay(TO, "who");
        llSetTimerEvent(1.0);
    }

    listen(integer channel, string name, key id, string message)
    {
        if (id != a && id != b && llGetOwnerKey(id) != owner)
        {
            return;
        }
        list words = llParseString2List(message, [" "], []);
        string kind = llList2String(words, 0);
        string prim = llList2String(words, 1);
        if (kind == "key")
        {
            if (prim == "A")
            {
                a = id;
                found = found | 1;
            }
            else
            {
                b = id;
                found = found | 2;
            }
            if (phase == 0 && found == 3)
            {
                phase = 1;
                emit("waiting", " drive=answer grant=128");
                llRegionSay(TO, "link " + (string)b);
            }
        }
        else if (kind == "perms")
        {
            emit("permissions", " prim=A got=" + llList2String(words, 2));
        }
        else if (kind == "linked" && phase == 1)
        {
            emit("linked", " bits=" + names(llList2Integer(words, 2)));
            phase = 4;
            ticks = 0;
        }
        else if (kind == "hello")
        {
            emit("reset", " prim=" + prim + " leg=" + how() + " where=" + llList2String(words, 2));
        }
        else if (kind == "ev")
        {
            string what = llList2String(words, 3);
            integer bits = llList2Integer(words, 4);
            string shown = (string)bits;
            if (what == "changed")
            {
                shown = names(bits);
            }
            emit(what, " prim=" + prim + " leg=" + llList2String(words, 2) + " bits=" + shown
                + " where=" + llList2String(words, 5));
        }
        else if (kind == "done" && phase == 2)
        {
            emit("leg", " leg=" + llList2String(words, 2) + " answered=1" + rest(words));
            phase = 3;
            ticks = 0;
            llRegionSay(TO, "report " + how());
        }
        else if (kind == "end" && phase == 3)
        {
            emit("child", " leg=" + llList2String(words, 2) + " answered=1" + rest(words));
            phase = 4;
            ticks = 0;
        }
    }

    timer()
    {
        ++ticks;
        if (phase == 0)
        {
            // The others may not have been listening yet.
            llRegionSay(TO, "who");
        }
        else if (phase == 2 && ticks >= 40)
        {
            emit("leg", " leg=" + how() + " answered=0");
            phase = 3;
            ticks = 0;
            llRegionSay(TO, "report " + how());
        }
        else if (phase == 3 && ticks >= 5)
        {
            emit("child", " leg=" + how() + " answered=0");
            phase = 4;
            ticks = 0;
        }
        else if (phase == 4 && ticks >= 2)
        {
            next();
        }
        else if (phase == 5 && ticks >= 2)
        {
            llSetTimerEvent(0.0);
            emit("end", "");
        }
    }
}
