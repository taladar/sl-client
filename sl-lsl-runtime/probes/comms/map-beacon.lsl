// probe: comms/map-beacon
// drive: touch
//
// What flags each option list of llMapBeacon becomes in the message it
// sends, which the runner notes as it arrives: no options, then BEACON_MAP
// with each pair of its two switches (open the map, give it the focus). One
// list in each touch, as Second Life sends only the first of a touch
// (comms/map-rate).
string ID = "comms/map-beacon";

integer touches;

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

point(list options)
{
    emit("point", " options=" + q(llList2CSV(options)));
    llMapBeacon(llGetRegionName(), <10.0, 20.0, 30.0>, options);
}

default
{
    state_entry()
    {
        emit("start", " region=" + q(llGetRegionName())
            + " channel=" + q(llGetEnv("sim_channel"))
            + " version=" + q(llGetEnv("sim_version")));
        llSetTimerEvent(20.0);
        emit("waiting", " drive=touch");
    }

    touch_start(integer count)
    {
        ++touches;
        if (touches == 1)
        {
            point([]);
        }
        else if (touches == 2)
        {
            point([BEACON_MAP, FALSE, FALSE]);
        }
        else if (touches == 3)
        {
            point([BEACON_MAP, FALSE, TRUE]);
        }
        else if (touches == 4)
        {
            point([BEACON_MAP, TRUE, FALSE]);
        }
        else if (touches == 5)
        {
            point([BEACON_MAP, TRUE, TRUE]);
            llSetTimerEvent(0.0);
            emit("end", "");
        }
        if (touches < 5)
        {
            llSetTimerEvent(20.0);
            emit("waiting", " drive=touch");
        }
    }

    timer()
    {
        llSetTimerEvent(0.0);
        emit("timed-out", " touches=" + (string)touches);
        emit("end", "");
    }
}
