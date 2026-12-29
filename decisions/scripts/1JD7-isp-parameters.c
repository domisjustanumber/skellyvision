// SPDX-License-Identifier: MIT
/*
 * Send one fixed set of parameters to the ISP of the RV1126B, then save NV12 pictures of its main path.
 * It made the measurements of ADR-1JD7. The formats of the media nodes must be set before (media path 1920x1080).
 *
 * Build: <aarch64 gcc> -O2 -Wall -static -I <kernel>/include/uapi 1JD7-isp-parameters.c -lm
 * Run:   isp-parameters <params node> <video node> <out file> <pictures> <black> <red> <blue> <gamma 0|1> <m0> .. <m8>
 *        black is in 12-bit units; m is the colour matrix for linear RGB, row by row.
 */
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <unistd.h>
#include <linux/videodev2.h>
#include <linux/rk-isp35-config.h>

#define SKIP 10 /* pictures before the first saved one */

static void check(int bad, const char *what)
{
	if (bad) {
		perror(what);
		exit(1);
	}
}

static int fixed(double value, double one, double low, double high)
{
	double v = round(value * one);

	if (v < low || v > high) {
		fprintf(stderr, "value %f does not fit the register\n", value);
		exit(1);
	}
	return v;
}

/* The input values of the 49 points of the gamma table: 8 steps of 1, then 4 steps for each half octave. */
static int gamma_x(int i)
{
	int x = 0, step = 1, n;

	for (n = 0; n < i; n++) {
		if (n >= 8 && n < 40 && (n - 8) % 4 == 0)
			step *= 2;
		x += step;
	}
	return x;
}

static double srgb(double v)
{
	return v <= 0.0031308 ? 12.92 * v : 1.055 * pow(v, 1 / 2.4) - 0.055;
}

static void fill(struct isp35_isp_params_cfg *p, char **a)
{
	unsigned long long on = ISP35_MODULE_BLS | ISP35_MODULE_AWB_GAIN | ISP35_MODULE_CCM | ISP35_MODULE_GOC;
	struct isp32_awb_gain_cfg *g = &p->others.awb_gain_cfg;
	struct isp33_ccm_cfg *c = &p->others.ccm_cfg;
	int black = fixed(atof(a[0]), 1, 0, 1023), i;
	double white = 4095.0 / (4095 - black); /* gives the range back that the black level takes */
	int r = fixed(atof(a[1]) * white, 256, 1, 16383), b = fixed(atof(a[2]) * white, 256, 1, 16383);
	int green = fixed(white, 256, 1, 16383), m[9];

	memset(p, 0, sizeof(*p));
	p->module_en_update = p->module_cfg_update = on;
	p->module_ens = atoi(a[3]) ? on : on & ~ISP35_MODULE_GOC;

	p->others.bls_cfg.fixed_val = (struct isp2x_bls_fixed_val){ black, black, black, black };
	p->others.bls_cfg.isp_ob_predgain = 256;
	p->others.bls_cfg.isp_ob_max = 0xfff;

	g->awb1_gain_gb = g->awb1_gain_gr = g->awb1_gain_b = g->awb1_gain_r = 256;
	g->gain0_green_b = g->gain0_green_r = g->gain1_green_b = g->gain1_green_r = green;
	g->gain2_green_b = g->gain2_green_r = green;
	g->gain0_red = g->gain1_red = g->gain2_red = r;
	g->gain0_blue = g->gain1_blue = g->gain2_blue = b;

	for (i = 0; i < 9; i++) /* the register holds the difference to the identity matrix */
		m[i] = fixed(atof(a[4 + i]) - (i % 4 == 0), 128, -1024, 1023);
	c->coeff0_r = m[0], c->coeff1_r = m[1], c->coeff2_r = m[2];
	c->coeff0_g = m[3], c->coeff1_g = m[4], c->coeff2_g = m[5];
	c->coeff0_b = m[6], c->coeff1_b = m[7], c->coeff2_b = m[8];
	c->highy_adjust_dis = 1;
	c->coeff0_y = c->color_coef0_r2y = 38;
	c->coeff1_y = c->color_coef1_g2y = 75;
	c->coeff2_y = c->color_coef2_b2y = 15;
	c->color_enh_rat_max = 1024;
	for (i = 0; i < ISP35_CCM_CURVE_NUM; i++)
		c->alp_y[i] = 1024; /* the full matrix at each brightness */
	for (i = 0; i < ISP35_CCM_HF_FACTOR_NUM; i++)
		c->hf_factor[i] = 1024;

	p->others.gammaout_cfg.finalx4_dense_en = 1;
	for (i = 0; i < ISP35_GAMMA_OUT_MAX_SAMPLES; i++)
		p->others.gammaout_cfg.gamma_y[i] = fixed(srgb(fmin(gamma_x(i), 4095) / 4095), 4095, 0, 4095);
}

int main(int argc, char **argv)
{
	static const int meta = V4L2_BUF_TYPE_META_OUTPUT, video = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
	struct v4l2_requestbuffers req = { .count = 1, .type = meta, .memory = V4L2_MEMORY_MMAP };
	struct v4l2_buffer buf = { .type = meta, .memory = V4L2_MEMORY_MMAP };
	struct v4l2_plane plane = { 0 };
	void *map[4];
	int pfd, vfd, count, i;
	FILE *out;

	if (argc != 18 || gamma_x(48) != 4096 || gamma_x(36) != 1024) {
		fprintf(stderr, "see the first comment of the source for the arguments\n");
		return 2;
	}
	count = atoi(argv[4]);
	pfd = open(argv[1], O_RDWR);
	check(pfd < 0, argv[1]);
	vfd = open(argv[2], O_RDWR);
	check(vfd < 0, argv[2]);
	out = fopen(argv[3], "wb");
	check(!out, argv[3]);

	check(ioctl(pfd, VIDIOC_REQBUFS, &req), "params REQBUFS");
	check(ioctl(pfd, VIDIOC_QUERYBUF, &buf), "params QUERYBUF");
	if (buf.length < sizeof(struct isp35_isp_params_cfg)) {
		fprintf(stderr, "the driver has a different parameter struct\n");
		return 1;
	}
	map[0] = mmap(NULL, buf.length, PROT_READ | PROT_WRITE, MAP_SHARED, pfd, buf.m.offset);
	check(map[0] == MAP_FAILED, "params mmap");
	fill(map[0], argv + 5);
	buf.bytesused = buf.length;
	check(ioctl(pfd, VIDIOC_STREAMON, &meta), "params STREAMON");
	check(ioctl(pfd, VIDIOC_QBUF, &buf), "params QBUF");

	req = (struct v4l2_requestbuffers){ .count = 4, .type = video, .memory = V4L2_MEMORY_MMAP };
	check(ioctl(vfd, VIDIOC_REQBUFS, &req), "video REQBUFS");
	for (i = 0; i < 4; i++) {
		buf = (struct v4l2_buffer){ .index = i, .type = video, .memory = V4L2_MEMORY_MMAP,
					    .length = 1, .m.planes = &plane };
		check(ioctl(vfd, VIDIOC_QUERYBUF, &buf), "video QUERYBUF");
		map[i] = mmap(NULL, plane.length, PROT_READ, MAP_SHARED, vfd, plane.m.mem_offset);
		check(map[i] == MAP_FAILED, "video mmap");
		check(ioctl(vfd, VIDIOC_QBUF, &buf), "video QBUF");
	}
	check(ioctl(vfd, VIDIOC_STREAMON, &video), "video STREAMON");
	for (i = 0; i < count + SKIP; i++) {
		buf = (struct v4l2_buffer){ .type = video, .memory = V4L2_MEMORY_MMAP, .length = 1, .m.planes = &plane };
		check(ioctl(vfd, VIDIOC_DQBUF, &buf), "video DQBUF");
		if (i >= SKIP)
			check(fwrite(map[buf.index], plane.bytesused, 1, out) != 1, "write");
		check(ioctl(vfd, VIDIOC_QBUF, &buf), "video QBUF");
	}
	check(fclose(out), "close");
	ioctl(vfd, VIDIOC_STREAMOFF, &video);
	ioctl(pfd, VIDIOC_STREAMOFF, &meta);
	return 0;
}
